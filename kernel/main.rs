//! main.rs — the kernel's root file: its list of modules, kmain(), and the
//!           order in which Heniek starts
//!
//! The Rust compiler is given this one file (the Makefile runs
//! `rustc ... kernel/main.rs`), and finds every other file of the kernel from
//! the `mod` lines below: kernel/*.rs next to this file, and the other folders
//! (cpu/, board/, drivers/, lib/) through `#[path]`, so the folders stay one
//! level deep (PRD 0006 LAY-1).
//!
//! `#![no_std]`: there is no operating system below us, so no Rust standard
//! library (files, threads, heap). We use only `core`, the part of Rust that
//! needs nothing but a CPU. `#![no_main]`: nobody calls a `main()`; the CPU
//! starts at `_start` in cpu/boot.rs, which calls `kmain()` below.
//!
//! cpu/boot.rs has done the minimum needed to run Rust (a stack, zeroed .bss,
//! EL1, exception vectors) and calls kmain() with the Exception Level we were
//! started at. The start-up order:
//!   1. start the board's devices (the UART),
//!   2. read the EFI loader's boot info record, if it left one, and find the
//!      screen (drivers/screen.rs): from here on, output appears on both,
//!   3. print a banner, and what screen we got,
//!   4. find the USB controller on PCI Express (drivers/usb.rs) and the
//!      interrupt controller (drivers/gic.rs, so the CPU can sleep when idle),
//!      build the page tables and turn on the MMU (cpu/mmu.rs), which separates
//!      kernel memory from user memory, then start USB: keyboards and mice,
//!   5. optionally run a crash test (KERNEL_TEST=..., for `make test`),
//!   6. load the shell into user memory and start it at EL0
//!      (kernel/user_loader.rs). That never returns: from now on the kernel
//!      only runs when the shell makes a system call or breaks a rule, or when
//!      the timer ticks (kernel/idle.rs).
//!
//! Read next: board/qemu_virt.rs (board::init), drivers/uart.rs,
//!            drivers/screen.rs, cpu/mmu.rs, drivers/usb.rs, then
//!            kernel/user_loader.rs.

#![no_std]
#![no_main]
// Each board (and test) build uses a different part of the kernel: the Pi
// never touches the PSCI code, QEMU never the GPU mailbox. Rust would warn
// about every item one particular build leaves unused, so we turn that off.
#![allow(dead_code)]

// First, so its kprint! macro can be used by every module after it.
#[macro_use]
mod console;

#[path = "../board/mod.rs"]
mod board;
mod boot_info;
#[path = "../cpu/mod.rs"]
mod cpu;
#[path = "../drivers/mod.rs"]
mod drivers;
mod idle;
#[path = "../lib/mod.rs"]
mod lib;
mod panic;
mod syscall;
mod syscall_abi;
mod uaccess;
mod user_loader;

// The report descriptor parser's test (tests/hidparse.rs) is test-only code.
#[cfg(kernel_test = "hidparse")]
#[path = "../tests/hidparse.rs"]
mod hidparse;

use cpu::{current_el, mmu, read_sysreg};
use drivers::screen::{self, Colour};
use drivers::usb;
use lib::global::Global;

/// Facts recorded at boot.
static BOOT_EL: Global<u32> = Global::new(0);
static BOOT_TICKS: Global<u64> = Global::new(0);

/// The Exception Level we were started at (1 or 2), as found by cpu/boot.rs.
pub fn boot_el() -> u32 {
    BOOT_EL.get()
}

/// The value of the system timer's counter at boot, for `uptime`.
pub fn boot_ticks() -> u64 {
    BOOT_TICKS.get()
}

/// The git commit we were built from, passed in by the Makefile (BLD-4).
const VERSION: &str = env!("HENIEK_VERSION");

/// Crash tests, compiled in only for test builds (make KERNEL_TEST=...). They
/// prove that exceptions are caught and reported (PRD 0001 acceptance criteria
/// 2 and 3) instead of hanging silently.
fn run_kernel_test() {
    #[cfg(kernel_test = "brk")]
    {
        kprint!("KERNEL_TEST: executing a breakpoint instruction (brk)\n");
        // SAFETY: not safe at all, on purpose: it must crash.
        unsafe { core::arch::asm!("brk #0") };
    }
    #[cfg(kernel_test = "abort")]
    {
        kprint!("KERNEL_TEST: reading an address with nothing behind it\n");
        // SAFETY: as above: reading where nothing is mapped must crash.
        let value = unsafe { core::ptr::read_volatile(board::UNMAPPED_ADDRESS as *const u32) };
        kprint!("read {:x}\n", value);
    }
    #[cfg(kernel_test = "stack")]
    {
        kprint!("KERNEL_TEST: recursing until the stack overflows into the guard page\n");
        kprint!("result {}\n", use_up_the_stack(0));
    }
    #[cfg(kernel_test = "hidparse")]
    hidparse::run();
}

/// Calls itself with 256 bytes of stack each time, until the stack runs into
/// the unmapped guard page below it (PRD 0005 MMU-7). `black_box` stops the
/// compiler from optimizing the recursion away (and STOP is never set).
#[cfg(kernel_test = "stack")]
fn use_up_the_stack(depth: u32) -> u32 {
    static STOP: Global<bool> = Global::new(false);
    let mut space = [0u8; 256];
    space[0] = depth as u8;
    let space = core::hint::black_box(&mut space);
    if core::hint::black_box(STOP.get()) {
        return space[0] as u32;
    }
    use_up_the_stack(depth + 1) + space[0] as u32
}

/// The first Rust function, called by cpu/boot.rs. Never returns.
pub extern "C" fn kmain(started_at_el: u64, boot_info_address: u64) -> ! {
    BOOT_EL.set(started_at_el as u32);
    // CNTPCT_EL0 is the system counter: it ticks at a fixed rate (CNTFRQ_EL0
    // ticks per second) from power-on. Remember where we started.
    BOOT_TICKS.set(read_sysreg!(cntpct_el0));

    board::init();
    // Both before the MMU is on: the boot info page won't be mapped then, and
    // the screen's framebuffer must be known to build the page tables.
    boot_info::read(boot_info_address);
    screen::init();

    // The banner: version, the level we run at, and the timer frequency (BOOT-8).
    screen::set_colour(Colour::Banner);
    kprint!("Heniek {} (EL{}, timer {} Hz)\n", VERSION, current_el(), read_sysreg!(cntfrq_el0));
    screen::set_colour(Colour::Normal);
    if boot_el() != current_el() {
        kprint!("(started at EL{}, dropped to EL{})\n", boot_el(), current_el());
    }
    screen::print_status();

    // Also before the MMU: PCI configuration space isn't mapped either. This
    // adds the USB controller's registers to what the page tables will map.
    usb::find_controller();
    idle::init(); // the GIC: also before the MMU, which maps what it needs

    if let Some((base, size)) = screen::memory() {
        mmu::add_region(base, size, mmu::RegionKind::Framebuffer);
    }
    mmu::init();
    kprint!("MMU on: kernel memory is protected from user programs.\n");
    usb::init();

    run_kernel_test();

    user_loader::program_start();
}
