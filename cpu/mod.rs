//! cpu/mod.rs — small helpers for talking to the AArch64 CPU, and the list of cpu/ files
//!
//! The CPU has many "system registers" that are not ordinary memory: they
//! control the MMU (Memory Management Unit), say which core we are running on,
//! report why an exception happened, and so on. Rust has no syntax for them, so
//! we use two assembly instructions wrapped in macros:
//!
//! ```text
//! mrs  x0, REGISTER   "Move to Register from System register"  (read)
//! msr  REGISTER, x0   "Move to System Register from register"  (write)
//! ```
//!
//! Everything that touches a system register goes through `read_sysreg!` and
//! `write_sysreg!` below, so you can grep for them to find every place where
//! Heniek talks to the CPU directly (PRD 0006 STY-5). Reading is harmless, so
//! `read_sysreg!` can be used anywhere. Writing can change how the CPU works
//! (switch the MMU off, say), so `write_sysreg!` must sit inside an `unsafe`
//! block: a sign for the reader that this line needs care.
//!
//! Read next: cpu/boot.rs, the very first code that runs.
//! Reference: Arm Architecture Reference Manual for A-profile (the "Arm ARM"),
//!            chapter D13 "AArch64 System Register Descriptions".

pub mod boot;
pub mod exceptions;
pub mod mmu;
pub mod usermode;
pub mod vectors;

/// Read a system register by name, e.g. `read_sysreg!(mpidr_el1)`.
/// `stringify!` turns the name into text that is pasted into the instruction.
macro_rules! read_sysreg {
    ($register:ident) => {{
        let value: u64;
        // SAFETY: reading a system register has no side effects on memory.
        // (allow: the read may sit inside a caller's own unsafe block.)
        #[allow(unused_unsafe)]
        unsafe {
            core::arch::asm!(concat!("mrs {}, ", stringify!($register)), out(reg) value,
                             options(nostack, preserves_flags));
        }
        value
    }};
}
pub(crate) use read_sysreg;

/// Write a system register by name, e.g. `unsafe { write_sysreg!(vbar_el1, address) }`.
/// The caller's `unsafe` block is where the "this is fine" reasoning goes.
macro_rules! write_sysreg {
    ($register:ident, $value:expr) => {
        core::arch::asm!(concat!("msr ", stringify!($register), ", {}"), in(reg) ($value) as u64,
                         options(nostack, preserves_flags))
    };
}
pub(crate) use write_sysreg;

/// Barriers. Modern CPUs run instructions out of order and buffer memory
/// writes. Sometimes we must say "finish everything before going on":
///
/// - `isb`: Instruction Synchronization Barrier. Later instructions see the
///   effect of earlier system-register writes (e.g. turning on the MMU).
/// - `dsb ish`: Data Synchronization Barrier. All earlier memory accesses are
///   done; "ish" = for all cores in our "inner shareable" domain.
pub fn isb() {
    // SAFETY: a barrier only waits; it changes no state.
    unsafe { core::arch::asm!("isb", options(nostack, preserves_flags)) }
}

pub fn dsb_ish() {
    // SAFETY: as for isb.
    unsafe { core::arch::asm!("dsb ish", options(nostack, preserves_flags)) }
}

/// Stop this core forever. `wfe` ("wait for event") is a low-power sleep, so a
/// stopped Heniek doesn't burn 100% of a host core in QEMU. `-> !` is Rust's
/// way of saying "never returns".
pub fn halt() -> ! {
    loop {
        // SAFETY: sleeping until an event changes nothing.
        unsafe { core::arch::asm!("wfe", options(nomem, nostack, preserves_flags)) }
    }
}

/// CurrentEL holds the Exception Level we are running at in bits [3:2].
/// EL0 = user programs, EL1 = the kernel, EL2 = hypervisor, EL3 = firmware.
pub fn current_el() -> u32 {
    ((read_sysreg!(CurrentEL) >> 2) & 3) as u32
}

/// ESR_EL1, the Exception Syndrome Register, says *why* an exception happened.
/// Its top 6 bits (31:26) are the Exception Class (EC); for example 0x15 means
/// "an SVC instruction" (a system call) and 0x25 means "data abort" (a bad
/// memory access). The rest (ISS, Instruction Specific Syndrome) holds details.
const ESR_EC_SHIFT: u64 = 26;
const ESR_EC_MASK: u64 = 0x3f;

/// Exception Classes Heniek handles specially.
pub const EC_SVC_AARCH64: u32 = 0x15; // a system call (`svc`) from 64-bit code
pub const EC_INSTRUCTION_ABORT_LOWER: u32 = 0x20; // EL0 fetched code from a forbidden address
pub const EC_DATA_ABORT_LOWER: u32 = 0x24; // EL0 read or wrote a forbidden address

pub fn esr_exception_class(esr: u64) -> u32 {
    ((esr >> ESR_EC_SHIFT) & ESR_EC_MASK) as u32
}

/// Read 32 bits where a device may or may not be (cpu/vectors.rs): if nothing
/// answers, the fault is caught and `None` returned instead of a panic. Only at
/// boot, before any user program runs.
pub fn probe_read32(address: u64) -> Option<u32> {
    // SAFETY: the vector code turns a fault at this read into PROBE_NOTHING.
    let value = unsafe { vectors::probe_read32(address) };
    if value == vectors::PROBE_NOTHING { None } else { Some(value as u32) }
}
