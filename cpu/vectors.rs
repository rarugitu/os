//! vectors.rs — the exception vector table: where the CPU jumps when
//!              something unusual happens
//!
//! An "exception" on AArch64 is any event that makes the CPU stop what it's
//! doing and jump to the operating system: a crash (reading a bad address, an
//! undefined instruction), a breakpoint, a system call from a user program, or
//! an interrupt. The CPU doesn't call a function by name; instead it jumps to a
//! fixed offset inside a table whose address is in VBAR_EL1 (set by
//! cpu/boot.rs).
//!
//! The table has 16 slots of 128 bytes (32 instructions) each. Which slot is
//! used depends on *what* happened and *where* we were (EXC-1):
//!
//! ```text
//! offset   where the CPU was when it happened          kind of event
//! 0x000    current EL, using SP_EL0 ("EL1t")           sync / IRQ / FIQ / SError
//! 0x200    current EL, using its own SP ("EL1h")       sync / IRQ / FIQ / SError
//! 0x400    a lower EL (e.g. a user program), 64-bit    sync / IRQ / FIQ / SError
//! 0x600    a lower EL, 32-bit                          sync / IRQ / FIQ / SError
//!
//! sync    = caused by the instruction itself (bad access, brk, svc, ...)
//! IRQ/FIQ = interrupts from devices (only the timer's, PRD 0011)
//! SError  = "System Error", an asynchronous hardware error report
//! ```
//!
//! Heniek uses two slots for normal work, both from the user program: slot 8,
//! "lower EL, 64-bit, synchronous" (a system call, or a forbidden action), and
//! slot 9, "lower EL, 64-bit, IRQ" (the timer's 1 ms tick). They branch to
//! cpu/usermode.rs.
//!
//! Every other slot means "the kernel hit something unexpected": it saves the
//! registers and calls `exception_panic()` in cpu/exceptions.rs, which prints
//! everything it knows and halts (EXC-2/3).
//!
//! With one exception: `probe_read32()`, at the end of this file, reads an
//! address where a device may or may not be. If nothing answers, the read
//! faults, and instead of panicking we continue at the probe's "nothing there"
//! exit. That's how the Pi kernel learns it runs in QEMU, which has no PCIe
//! controller (board/rpi4_pcie.rs).
//!
//! Read next: cpu/exceptions.rs, then cpu/usermode.rs.
//! Reference: Arm ARM, D1.10 "Exception entry" and D1.10.2 "Exception vectors".

use super::exceptions::{FRAME_ELR, FRAME_SIZE, FRAME_SP, FRAME_SPSR, exception_panic};
use crate::lib::global::Global;

/// What `probe_read32` returns when nothing answered: more than 32 bits can hold.
pub const PROBE_NOTHING: u64 = !0;

/// The panic stack: 4 KiB that nothing else uses (see PANIC_SLOT below). It is
/// a zeroed static, so it lives in .bss and costs no space in the image file.
const PANIC_STACK_SIZE: usize = 4096;
#[repr(C, align(16))]
struct PanicStack([u8; PANIC_STACK_SIZE]);
static PANIC_STACK: Global<PanicStack> = Global::new(PanicStack([0; PANIC_STACK_SIZE]));

/// PANIC_SLOT: the code placed in one vector slot, for slot number `$kind`.
///
/// This is the subtle part: an exception may have been caused by a broken
/// stack (for example a stack overflow). If we pushed registers onto that same
/// stack we would just fault again, forever. So we first switch to a small,
/// separate "panic stack" that is only used here.
///
/// Switching needs a free register, but every register still holds the
/// crashed code's value, which we want to print. We park two of them in spare
/// system registers first:
///   TPIDR_EL1  a "thread ID" register the OS may use freely -> holds x0
///   SP_EL0     the user-mode stack pointer; unused while the kernel
///              crashes -> holds the old sp
macro_rules! panic_slot {
    ($kind:literal) => {
        concat!(
            "    .balign 0x80\n",                       // every slot starts on a 128-byte boundary
            "    msr     tpidr_el1, x0\n",              // save x0 somewhere safe
            "    mov     x0, sp\n",
            "    msr     sp_el0, x0\n",                 // save the old stack pointer
            "    adrp    x0, {stack}\n",                // address of the panic stack (page part)
            "    add     x0, x0, :lo12:{stack}\n",      // ... plus the low 12 bits
            "    add     x0, x0, #{stack_size}\n",      // its top: stacks grow down
            "    mov     sp, x0\n",                     // now running on the panic stack
            "    mov     x0, #", $kind, "\n",           // which of the 16 slots we came through
            "    b       panic_entry\n",
        )
    };
}

core::arch::global_asm!(
    ".section .text.vectors, \"ax\"",
    // The table must start on a 2 KiB boundary (0x800): the CPU ignores the
    // low 11 bits of VBAR_EL1. Each of the 16 slots is 128 bytes (0x80).
    ".balign 0x800",
    ".global exception_vectors",
    "exception_vectors:",
    // 0x000: current EL with SP_EL0. Heniek's kernel never runs like this.
    panic_slot!("0"),                         // synchronous
    panic_slot!("1"),                         // IRQ
    panic_slot!("2"),                         // FIQ
    panic_slot!("3"),                         // SError
    // 0x200: current EL with SP_EL1: the kernel itself went wrong.
    panic_slot!("4"),
    panic_slot!("5"),
    panic_slot!("6"),
    panic_slot!("7"),
    // 0x400: from a lower EL in 64-bit mode: the user program. Synchronous =
    // a system call or a fault; IRQ = the timer's tick (PRD 0011 BRK-1). Both
    // are handled in cpu/usermode.rs.
    "    .balign 0x80",
    "    b       user_exception_entry",
    "    .balign 0x80",
    "    b       user_interrupt_entry",
    panic_slot!("10"),
    panic_slot!("11"),
    // 0x600: from a lower EL in 32-bit mode. Heniek never runs 32-bit code.
    panic_slot!("12"),
    panic_slot!("13"),
    panic_slot!("14"),
    panic_slot!("15"),

    // panic_entry: build a trap frame on the panic stack and call
    //     exception_panic(kind, frame)
    // On entry: x0 = slot number, TPIDR_EL1 = original x0, SP_EL0 = original sp.
    // All other registers still hold their values from the moment of the crash.
    "panic_entry:",
    "    sub     sp, sp, #{frame_size}",   // make room for the frame
    crate::save_x0_to_x30!(),               // (macro in cpu/exceptions.rs)
    "    mrs     x1, tpidr_el1",            // the real x0 we parked earlier...
    "    str     x1, [sp, #0]",             // ...overwrites the slot number in the frame
    "    mrs     x1, sp_el0",               // the real sp at the time of the crash
    "    str     x1, [sp, #{frame_sp}]",
    "    mrs     x1, elr_el1",              // where it happened
    "    str     x1, [sp, #{frame_elr}]",
    "    mrs     x1, spsr_el1",             // CPU state at that moment
    "    str     x1, [sp, #{frame_spsr}]",
    "    cmp     x0, #4",                   // the kernel's own synchronous fault...
    "    b.ne    1f",
    "    mrs     x1, elr_el1",              // ...at the probe's read?
    "    adr     x2, probe_read_instruction",
    "    cmp     x1, x2",
    "    b.eq    probe_failed",
    "1:  mov     x1, sp",                   // 2nd argument: pointer to the frame
    "    bl      {exception_panic}",        // 1st argument (x0) is still the slot number
    "    b       .",                        // exception_panic never returns

    // The probe's read faulted: go back to the kernel's own stack, and on to
    // probe_read_nothing instead of the read. Its other registers are as they
    // were; x0-x2 belong to probe_read32 (a function may change them), and
    // its return address in x30 is untouched. Only SP_EL0, the user program's
    // stack pointer, was used to park sp: so probes are for boot, before any
    // user program runs.
    "probe_failed:",
    "    adr     x1, probe_read_nothing",
    "    msr     elr_el1, x1",              // eret continues there
    "    ldr     x1, [sp, #{frame_sp}]",    // the stack pointer from before the fault
    "    mov     sp, x1",
    "    eret",                             // back to EL1, as before the fault

    // u64 probe_read32(u64 address): read 32 bits at `address`, or return
    // PROBE_NOTHING if nothing answered.
    ".section .text.probe, \"ax\"",
    ".global probe_read32",
    "probe_read32:",
    "    mov     x1, x0",
    "probe_read_instruction:",
    "    ldr     w0, [x1]",                 // may fault: see probe_failed above
    "    ret",
    "probe_read_nothing:",
    "    mov     x0, #-1",                  // PROBE_NOTHING: more than 32 bits can hold
    "    ret",
    stack = sym PANIC_STACK,
    stack_size = const PANIC_STACK_SIZE,
    frame_size = const FRAME_SIZE,
    frame_sp = const FRAME_SP,
    frame_elr = const FRAME_ELR,
    frame_spsr = const FRAME_SPSR,
    exception_panic = sym exception_panic,
);

unsafe extern "C" {
    /// The probe above. `unsafe`: reading an arbitrary address is.
    pub fn probe_read32(address: u64) -> u64;
}
