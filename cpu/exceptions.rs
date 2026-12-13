//! exceptions.rs — the saved register set ("trap frame"), and what Heniek does
//!                 when the CPU reports an exception
//!
//! When an exception happens, the assembly code (cpu/vectors.rs and
//! cpu/usermode.rs) stores every general-purpose register into memory in
//! exactly the layout of `TrapFrame` below, then hands Rust a pointer to it.
//! Both sides must agree byte for byte, so the assembly takes its offsets from
//! the struct itself (`offset_of!`), and the compiler checks the size.
//!
//! There are two very different cases:
//!
//!   The user program caused it (`handle_user_exception`, M3):
//!     either it asked for a service with `svc` (a system call), which we pass
//!     to kernel/syscall.rs, or it did something forbidden (touched kernel
//!     memory, ran a privileged instruction). Then we report it in one line
//!     and restart the program. The kernel itself is fine.
//!
//!   The kernel caused it (`exception_panic`):
//!     that's always a bug, so we print a detailed report (a "register dump")
//!     and stop the machine. Halting loudly is much kinder than carrying on
//!     with corrupted state: you get a clear message instead of a mystery
//!     (PRD 0000, principle "Fail loudly"; EXC-2, EXC-3).
//!
//! How to read a dump:
//!   ESR_EL1  *why* it happened. The Exception Class (EC) is decoded to a name.
//!   ELR_EL1  *where*: the address of the instruction that failed. Look it up
//!            with:  llvm-addr2line -e build/qemu-virt/kernel.elf 0x<ELR>
//!   FAR_EL1  for memory faults: the address that was being accessed.
//!
//! Read next: kernel/panic.rs, the same idea for errors the kernel detects itself.
//! Reference: Arm ARM, D17.2.37 "ESR_EL1" (the list of Exception Classes).

use core::mem::{offset_of, size_of};

use super::{esr_exception_class, halt, read_sysreg, EC_SVC_AARCH64};
use crate::drivers::screen::{self, Colour};
use crate::{syscall, user_loader};

/// A trap frame: x0 ... x30 (31 registers x 8 bytes = 248 bytes), then the
/// stack pointer, ELR_EL1 and SPSR_EL1. 34 x 8 = 272 bytes, a multiple of 16 as
/// the stack pointer requires. `repr(C)`: lay the fields out in this order,
/// with no reordering (Rust may otherwise reorder a struct's fields).
#[repr(C)]
pub struct TrapFrame {
    pub x: [u64; 31], // x0 .. x30 (x30 is the "link register": a return address)
    pub sp: u64,      // stack pointer when the exception happened
    pub elr: u64,     // ELR_EL1: where to continue, or the instruction that failed
    pub spsr: u64,    // SPSR_EL1: saved CPU state (exception level, interrupt masks)
}

/// The offsets the assembly uses, taken from the struct.
pub const FRAME_SP: usize = offset_of!(TrapFrame, sp);
pub const FRAME_ELR: usize = offset_of!(TrapFrame, elr);
pub const FRAME_SPSR: usize = offset_of!(TrapFrame, spsr);
pub const FRAME_SIZE: usize = size_of::<TrapFrame>();
// Checked while compiling: a frame must keep the stack 16-byte aligned.
const _: () = assert!(FRAME_SIZE % 16 == 0);

impl TrapFrame {
    /// The Exception Level the CPU was at when the frame was saved (SPSR bits 3:2).
    pub fn exception_level(&self) -> u32 {
        ((self.spsr >> 2) & 3) as u32
    }
}

/// Store x0..x30 at [sp], two at a time ("stp" = store pair). A macro that
/// produces assembly text, used by cpu/vectors.rs and cpu/usermode.rs.
#[macro_export]
macro_rules! save_x0_to_x30 {
    () => {
        concat!(
            "    stp     x0, x1, [sp, #0]\n",
            "    stp     x2, x3, [sp, #16]\n",
            "    stp     x4, x5, [sp, #32]\n",
            "    stp     x6, x7, [sp, #48]\n",
            "    stp     x8, x9, [sp, #64]\n",
            "    stp     x10, x11, [sp, #80]\n",
            "    stp     x12, x13, [sp, #96]\n",
            "    stp     x14, x15, [sp, #112]\n",
            "    stp     x16, x17, [sp, #128]\n",
            "    stp     x18, x19, [sp, #144]\n",
            "    stp     x20, x21, [sp, #160]\n",
            "    stp     x22, x23, [sp, #176]\n",
            "    stp     x24, x25, [sp, #192]\n",
            "    stp     x26, x27, [sp, #208]\n",
            "    stp     x28, x29, [sp, #224]\n",
            "    str     x30, [sp, #240]\n",
        )
    };
}

/// The reverse: load x0..x30 back from [sp] ("ldp" = load pair).
#[macro_export]
macro_rules! restore_x0_to_x30 {
    () => {
        concat!(
            "    ldp     x0, x1, [sp, #0]\n",
            "    ldp     x2, x3, [sp, #16]\n",
            "    ldp     x4, x5, [sp, #32]\n",
            "    ldp     x6, x7, [sp, #48]\n",
            "    ldp     x8, x9, [sp, #64]\n",
            "    ldp     x10, x11, [sp, #80]\n",
            "    ldp     x12, x13, [sp, #96]\n",
            "    ldp     x14, x15, [sp, #112]\n",
            "    ldp     x16, x17, [sp, #128]\n",
            "    ldp     x18, x19, [sp, #144]\n",
            "    ldp     x20, x21, [sp, #160]\n",
            "    ldp     x22, x23, [sp, #176]\n",
            "    ldp     x24, x25, [sp, #192]\n",
            "    ldp     x26, x27, [sp, #208]\n",
            "    ldp     x28, x29, [sp, #224]\n",
            "    ldr     x30, [sp, #240]\n",
        )
    };
}

/// Exception Class values we know by name. Anything else is printed as a
/// number only. The full list is in the Arm ARM under ESR_EL1.
pub fn exception_class_name(exception_class: u32) -> &'static str {
    match exception_class {
        0x00 => "unknown reason / undefined instruction",
        0x01 => "WFI or WFE trapped",
        0x0e => "illegal execution state",
        0x15 => "SVC (system call)",
        0x16 => "HVC (hypervisor call)",
        0x17 => "SMC (secure monitor call)",
        0x18 => "system register access trapped",
        0x20 => "instruction abort from a lower EL",
        0x21 => "instruction abort, same EL",
        0x22 => "PC alignment fault",
        0x24 => "data abort from a lower EL",
        0x25 => "data abort, same EL",
        0x26 => "SP alignment fault",
        0x2f => "SError (system error)",
        0x3c => "BRK",
        _ => "?",
    }
}

/// Called from cpu/usermode.rs when the user program executes `svc` or faults.
pub extern "C" fn handle_user_exception(frame: &mut TrapFrame) {
    let esr = read_sysreg!(esr_el1);

    if esr_exception_class(esr) == EC_SVC_AARCH64 {
        syscall::dispatch(frame); // a system call: kernel/syscall.rs
        return; // back to cpu/usermode.rs, which returns to the program
    }
    // Anything else is the program breaking the rules. FAR_EL1 holds the
    // address it tried to use (for memory faults).
    user_loader::program_fault(frame, esr, read_sysreg!(far_el1));
}

unsafe extern "C" {
    /// The unmapped page just below the kernel stack, and the stack's bottom (linker.ld).
    static __stack_guard_page: u8;
    static __kernel_stack_bottom: u8;
}

/// The 16 vector-table slots, described in words (see the table in vectors.rs).
const SLOT_KINDS: [&str; 4] = ["synchronous", "IRQ", "FIQ", "SError"];
const SLOT_ORIGINS: [&str; 4] =
    ["current EL, SP_EL0", "current EL, SP_ELx", "lower EL, 64-bit", "lower EL, 32-bit"];

/// Print all 31 general-purpose registers, three per line.
fn print_registers(frame: &TrapFrame) {
    for (i, value) in frame.x.iter().enumerate() {
        kprint!("  x{:<2} {:016x}{}", i, value, if i % 3 == 2 { "\n" } else { "" });
    }
    kprint!("  sp  {:016x}\n", frame.sp);
}

/// Called from vectors.rs for anything the kernel can't handle. Never returns.
pub extern "C" fn exception_panic(vector_slot: u64, frame: &TrapFrame) -> ! {
    let esr = read_sysreg!(esr_el1);
    let far = read_sysreg!(far_el1);
    let ec = esr_exception_class(esr);
    let slot = vector_slot as usize % 16;

    screen::set_colour(Colour::Error); // red on the screen (SCR-11)
    kprint!("\n*** KERNEL PANIC: unexpected exception ***\n");
    kprint!("  vector : {} ({})\n", SLOT_KINDS[slot % 4], SLOT_ORIGINS[slot / 4]);
    kprint!("  ESR_EL1: {:016x}  EC={:#04x} ({})\n", esr, ec, exception_class_name(ec));
    kprint!("  ELR_EL1: {:016x}  <- the instruction that caused it\n", frame.elr);
    kprint!("  FAR_EL1: {:016x}  <- the address accessed (memory faults only)\n", far);
    let guard_page = &raw const __stack_guard_page as u64;
    let stack_bottom = &raw const __kernel_stack_bottom as u64;
    if far >= guard_page && far < stack_bottom {
        // The unmapped page below the stack (cpu/mmu.rs, MMU-7) was touched.
        kprint!("  (that's the stack guard page: the kernel stack overflowed)\n");
    }
    kprint!("  SPSR   : {:016x}\n", frame.spsr);
    print_registers(frame);
    kprint!("System halted.\n");
    halt();
}
