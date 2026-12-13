//! commands.rs — the shell's built-in commands
//!
//! Each command is an ordinary function that receives its words as a slice:
//! `words[0]` is the command name, `words[1]` the first argument, and so on. It
//! returns 0 on success, or 1 after printing an error.
//!
//! ---------------------------------------------------------------------------
//! Exercise: add your own command
//! ---------------------------------------------------------------------------
//! Let's add `hello NAME`, which prints "Hello, NAME!".
//!
//!  1. Write the function, next to the others below:
//!
//! ```text
//! fn hello(words: &[&str]) -> i32 {
//!     if words.len() != 2 {
//!         return print_usage("hello");
//!     }
//!     println!("Hello, {}!", words[1]);
//!     0
//! }
//! ```
//!
//!  2. Add a row to the COMMANDS table at the bottom of this file:
//!
//! ```text
//! Command { name: "hello", usage: "hello NAME", help: "say hello", run: hello },
//! ```
//!
//!  3. Add a test to tests/shell.txt, so CI checks it from now on:
//!
//! ```text
//! > hello Heniek
//! < ^Hello, Heniek!$
//! ```
//!
//!  4. Run `make test`, then `make run` and type `hello` yourself.
//! ---------------------------------------------------------------------------
//!
//! Read next: kernel/syscall.rs, the kernel side of the system calls used here.

use crate::shell::{parse_number, print_usage};
use crate::syscall_abi::{MouseState, POWER_OFF, POWER_REBOOT};
use crate::syscalls;

/// One built-in command: its name, how to use it, what it does, and the code.
pub struct Command {
    pub name: &'static str,  // what you type, e.g. "peek"
    pub usage: &'static str, // e.g. "peek ADDR [N]"
    pub help: &'static str,  // one-line description for `help`
    pub run: fn(&[&str]) -> i32, // the function; words[0] is the name
}

const PEEK_DEFAULT_BYTES: u64 = 64;
const PEEK_MAX_BYTES: u64 = 4096;
const PEEK_BYTES_PER_ROW: u64 = 16;
const PEEK_WORDS_PER_ROW: usize = 4;

const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;
const NANOSECONDS_PER_MILLISECOND: u64 = 1_000_000;

// MIDR_EL1 (Main ID Register) fields: who designed the CPU, and which model it is.
const MIDR_IMPLEMENTER_SHIFT: u64 = 24;
const MIDR_PART_SHIFT: u64 = 4;
const MIDR_PART_MASK: u64 = 0xfff;
const IMPLEMENTER_ARM: u64 = 0x41; // 'A' for Arm Ltd.
const PART_CORTEX_A53: u64 = 0xd03;
const PART_CORTEX_A72: u64 = 0xd08;
const PART_CORTEX_A76: u64 = 0xd0b;

// ---------------------------------------------------------------------- //

fn help(_words: &[&str]) -> i32 {
    for command in all() {
        println!("{:<16} {}", command.usage, command.help); // SH-20
    }
    0
}

fn echo(words: &[&str]) -> i32 {
    for (i, word) in words.iter().enumerate().skip(1) {
        print!("{}{}", if i > 1 { " " } else { "" }, word); // single spaces between words (SH-21)
    }
    println!();
    0
}

fn uptime(_words: &[&str]) -> i32 {
    let ns = syscalls::uptime();
    println!("{}.{:03} s", ns / NANOSECONDS_PER_SECOND,
             (ns % NANOSECONDS_PER_SECOND) / NANOSECONDS_PER_MILLISECOND); // SH-22
    0
}

/// Turn the part number from MIDR_EL1 into a CPU name we recognize.
fn cpu_name(midr: u64) -> &'static str {
    if (midr >> MIDR_IMPLEMENTER_SHIFT) & 0xff != IMPLEMENTER_ARM {
        return "unknown CPU";
    }
    match (midr >> MIDR_PART_SHIFT) & MIDR_PART_MASK {
        PART_CORTEX_A53 => "Arm Cortex-A53",
        PART_CORTEX_A72 => "Arm Cortex-A72",
        PART_CORTEX_A76 => "Arm Cortex-A76",
        _ => "an Arm CPU",
    }
}

fn info(_words: &[&str]) -> i32 {
    let Some(info) = syscalls::info() else {
        println!("info: the kernel refused");
        return 1;
    };
    println!("CPU          : {} (MIDR_EL1 {:x})", cpu_name(info.midr), info.midr);
    println!("Timer        : {} Hz", info.timer_hz);
    println!("Kernel       : EL{}, at {:#018x}, {} KiB of memory", info.kernel_el,
             info.kernel_base, info.kernel_size / 1024);
    if info.user_size != 0 {
        println!("This shell   : EL{}, user memory at {:#018x}, {} KiB", info.caller_el,
                 info.user_base, info.user_size / 1024);
    } else {
        println!("This shell   : EL{}, inside the kernel", info.caller_el);
    }
    if info.screen_width != 0 {
        println!("Screen       : {}x{}, 32 bpp, {}x{} characters", info.screen_width,
                 info.screen_height, info.screen_columns, info.screen_rows);
    } else {
        println!("Screen       : none");
    }
    if info.sleeps != 0 {
        // PRD 0011 IDLE-4
        println!("Idle         : {}.{}% of the time since boot", info.idle_permille / 10,
                 info.idle_permille % 10);
    } else {
        println!("Idle         : never: no interrupt controller, so the CPU polls");
    }
    0
}

/// Print one row of a hexdump: the address, four 32-bit words, then the bytes as text.
fn peek_row(address: u64, bytes: u64) {
    let mut row = [0u32; PEEK_WORDS_PER_ROW];
    print!("{:08x}:", address);
    for (i, word) in row.iter_mut().enumerate() {
        if (i as u64) * 4 < bytes {
            // Read memory one aligned 32-bit word at a time. SAFETY: none at
            // all, on purpose: `peek` reads any address you give it. If it's
            // not ours, the MMU stops us and the kernel reports a fault.
            *word = unsafe { core::ptr::read_volatile((address as *const u32).add(i)) };
            print!(" {:08x}", word);
        } else {
            print!("         ");
        }
    }
    print!("  ");
    // The same bytes as characters; '.' for anything unprintable. ARM is
    // little-endian: the lowest byte of each word comes first in memory.
    for i in 0..bytes as usize {
        let byte = (row[i / 4] >> (8 * (i % 4))) as u8;
        print!("{}", if (b' '..=b'~').contains(&byte) { byte as char } else { '.' });
    }
    println!();
}

fn peek(words: &[&str]) -> i32 {
    if words.len() < 2 || words.len() > 3 {
        return print_usage("peek");
    }
    let address = parse_number(words[1]);
    let count = if words.len() == 3 { parse_number(words[2]) } else { Some(PEEK_DEFAULT_BYTES) };
    let (Some(address), Some(count)) = (address, count) else {
        println!("peek: not a number (use decimal like 64 or hex like 0x40)");
        return 1;
    };
    if address % 4 != 0 {
        // We read whole 32-bit words, which must be 4-byte aligned on device
        // memory (and in M1/M2, when the MMU was off, on all memory).
        println!("peek: ADDR must be a multiple of 4");
        return 1;
    }
    if count == 0 || count > PEEK_MAX_BYTES {
        println!("peek: N must be between 1 and {}", PEEK_MAX_BYTES);
        return 1;
    }
    for offset in (0..count).step_by(PEEK_BYTES_PER_ROW as usize) {
        peek_row(address + offset, (count - offset).min(PEEK_BYTES_PER_ROW));
    }
    0
}

/// fault KIND: deliberately break the rules, to watch the kernel/user
/// isolation work (PRD 0005 SHU-4). Every kind makes the CPU raise an
/// exception. The kernel reports it, restarts the shell, and keeps running. If
/// any of the "isolation is broken" lines ever prints, something is wrong.
/// Every `unsafe` below is unsafe on purpose: that's the point of the command.
fn fault(words: &[&str]) -> i32 {
    let (2, Some(info)) = (words.len(), syscalls::info()) else {
        return print_usage("fault");
    };
    let kernel = info.kernel_base as *mut u32;
    match words[1] {
        "kread" => {
            println!("Reading kernel memory at {:#018x}...", info.kernel_base);
            println!("read {:x}: isolation is broken!", unsafe { kernel.read_volatile() });
        }
        "kwrite" => {
            println!("Writing kernel memory at {:#018x}...", info.kernel_base);
            unsafe { kernel.write_volatile(0) };
            println!("wrote it: isolation is broken!");
        }
        "kexec" => {
            println!("Jumping into kernel code at {:#018x}...", info.kernel_base);
            // Treat the kernel's first byte as a function, and call it.
            let function: extern "C" fn() = unsafe { core::mem::transmute(kernel) };
            function();
            println!("it ran: isolation is broken!");
        }
        "priv" => {
            println!("Reading SCTLR_EL1, a kernel-only register...");
            unsafe { core::arch::asm!("mrs {}, sctlr_el1", out(reg) _) };
            println!("it worked: isolation is broken!");
        }
        "dev" => {
            println!("Reading the UART's registers at {:#018x} directly...", info.uart_base);
            let uart = info.uart_base as *const u32;
            println!("read {:x}: isolation is broken!", unsafe { uart.read_volatile() });
        }
        _ => return print_usage("fault"),
    }
    1
}

/// mouse: show where the pointer is and which buttons are held, every time
/// that changes, until a key is pressed (PRD 0010 HID-5). The kernel reads the
/// USB mouse or tablet; we only ask it, over and over.
const BUTTON_LEFT: u32 = 1;
const BUTTON_RIGHT: u32 = 2;
const BUTTON_MIDDLE: u32 = 4;

fn mouse(_words: &[&str]) -> i32 {
    let mut now = match syscalls::mouse() {
        Some(state) if state.present != 0 => state,
        _ => {
            println!("no mouse");
            return 1;
        }
    };
    println!("Move the mouse; press any key to stop.");
    let mut shown = MouseState { x: -1, y: -1, ..MouseState::default() };
    while now.key_waiting == 0 {
        if (now.x, now.y, now.buttons) != (shown.x, shown.y, shown.buttons) {
            let button = |bit, letter| if now.buttons & bit != 0 { letter } else { '-' };
            println!("x={} y={} buttons={}{}{}", now.x, now.y, button(BUTTON_LEFT, 'L'),
                     button(BUTTON_MIDDLE, 'M'), button(BUTTON_RIGHT, 'R'));
            shown = now;
        }
        if let Some(state) = syscalls::mouse() {
            now = state;
        }
    }
    syscalls::read(&mut [0u8]); // the key that stopped us: don't leave it for the shell
    0
}

/// spin: loop forever, doing nothing, to show that Ctrl+C stops a program stuck
/// in a loop (PRD 0011 BRK-3). The kernel's 1 ms tick interrupts it, sees the
/// Ctrl+C, and starts the shell again (kernel/idle.rs).
fn spin(_words: &[&str]) -> i32 {
    println!("Spinning forever; press Ctrl+C to stop.");
    loop {
        core::hint::spin_loop(); // nothing: Rust's `loop` really runs forever
    }
}

/// sctest: call the kernel with bad arguments on purpose and print what it
/// answers. Built only for tests (make TEST_SYSCALLS=1); tests/syscalls.txt
/// checks the results (PRD 0003 TST-9).
#[cfg(test_syscalls)]
fn sctest(_words: &[&str]) -> i32 {
    use crate::syscall_abi::{SYSCALL_POWER, SYSCALL_READ, SYSCALL_SYSINFO, SYSCALL_WRITE};
    use syscalls::syscall;
    const BAD_HUGE_ADDRESS: u64 = 0xffff_ffff_ffff_fff0; // near the top of 64-bit space
    let line = |what: &str, result: i64| println!("sctest: {} = {}", what, result);

    let info = syscalls::info().unwrap_or_default();
    let user_end = info.user_base + info.user_size;
    let ok = b"ok\n";
    line("write(valid)", syscall(SYSCALL_WRITE, ok.as_ptr() as u64, 3));
    line("write(kernel address)", syscall(SYSCALL_WRITE, info.kernel_base, 16));
    line("write(past end of user memory)", syscall(SYSCALL_WRITE, user_end - 8, 16));
    line("write(wrapping length)", syscall(SYSCALL_WRITE, BAD_HUGE_ADDRESS, 32));
    line("read(kernel address)", syscall(SYSCALL_READ, info.kernel_base, 1));
    line("sysinfo(kernel address)", syscall(SYSCALL_SYSINFO, info.kernel_base, 0));
    line("sysinfo(device address)", syscall(SYSCALL_SYSINFO, info.uart_base, 0));
    line("power(7)", syscall(SYSCALL_POWER, 7, 0));
    line("syscall 99", syscall(99, 0, 0));
    0
}

fn reboot(_words: &[&str]) -> i32 {
    syscalls::power(POWER_REBOOT);
    println!("reboot: failed"); // only reached if the kernel couldn't do it
    1
}

fn poweroff(_words: &[&str]) -> i32 {
    syscalls::power(POWER_OFF);
    println!("poweroff: failed");
    1
}

/// The command table, in three parts so the test-only one can be left out of
/// normal builds (`#[cfg]` can remove a whole item, but not one row of a
/// table). `help` lists the commands in this order: see `all()`.
static COMMANDS: &[Command] = &[
    Command { name: "help", usage: "help", help: "list commands", run: help },
    Command { name: "echo", usage: "echo ARGS...", help: "print the arguments", run: echo },
    Command { name: "uptime", usage: "uptime", help: "seconds since boot", run: uptime },
    Command { name: "info", usage: "info", help: "CPU and system information", run: info },
    Command { name: "peek", usage: "peek ADDR [N]", help: "hexdump N bytes (default 64) at ADDR",
              run: peek },
    Command { name: "fault", usage: "fault KIND", help: "break a rule: kread kwrite kexec priv dev",
              run: fault },
    Command { name: "mouse", usage: "mouse", help: "show the mouse pointer and buttons, until a key",
              run: mouse },
    Command { name: "spin", usage: "spin", help: "loop forever, until Ctrl+C", run: spin },
];

#[cfg(test_syscalls)]
static TEST_COMMANDS: &[Command] = &[
    Command { name: "sctest", usage: "sctest", help: "test the kernel's system-call checks",
              run: sctest },
];
#[cfg(not(test_syscalls))]
static TEST_COMMANDS: &[Command] = &[];

static POWER_COMMANDS: &[Command] = &[
    Command { name: "reboot", usage: "reboot", help: "restart the machine", run: reboot },
    Command { name: "poweroff", usage: "poweroff", help: "switch the machine off", run: poweroff },
];

/// Every command, in `help` order.
pub fn all() -> impl Iterator<Item = &'static Command> {
    COMMANDS.iter().chain(TEST_COMMANDS).chain(POWER_COMMANDS)
}
