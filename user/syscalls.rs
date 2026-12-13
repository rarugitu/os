//! syscalls.rs — how the shell asks the kernel to do things
//!
//! The shell runs at EL0 and can't touch hardware or kernel memory. To print a
//! character, read a key, check the time or switch the machine off, it calls
//! one of these functions. Each executes `svc`, the "supervisor call"
//! instruction, to ask the kernel (kernel/syscall.rs):
//!
//! ```text
//! x8 = NUMBER        which service we want (numbers: kernel/syscall_abi.rs)
//! x0, x1 = arguments
//! svc #0             switch to EL1 and enter the kernel
//!                    ...the kernel carries out the request...
//! x0 = the result    back at the next instruction, at EL0
//! ```
//!
//! `syscall()` below is that, as inline assembly: `in("x8") number` puts the
//! number in x8, `inlateout("x0")` puts the first argument in x0 and takes the
//! result from there afterwards. Every other function is a thin, typed wrapper.
//!
//! (In M2, when the shell still lived inside the kernel, these were plain
//! function calls. The shell's code didn't have to change when they became real
//! system calls: that's the point of a narrow interface.)
//!
//! Read next: cpu/usermode.rs, what happens on the kernel side of `svc`.

use crate::syscall_abi::*;

/// Make any system call by number, valid or not. Returns what the kernel put in
/// x0. Also used directly by `sctest`, to check that the kernel rejects bad
/// requests.
pub fn syscall(number: u64, arg0: u64, arg1: u64) -> i64 {
    let result: i64;
    // SAFETY: `svc` hands control to the kernel, which checks every argument
    // (kernel/uaccess.rs); a bad one gives an error code, not a crash.
    unsafe {
        core::arch::asm!("svc #0", in("x8") number, inlateout("x0") arg0 as i64 => result,
                         in("x1") arg1, options(nostack));
    }
    result
}

/// Write bytes to the console. Returns the number written, or a negative error.
pub fn write(bytes: &[u8]) -> i64 {
    syscall(SYSCALL_WRITE, bytes.as_ptr() as u64, bytes.len() as u64)
}

/// Wait for at least one byte from the console; returns how many were read.
pub fn read(buffer: &mut [u8]) -> i64 {
    syscall(SYSCALL_READ, buffer.as_mut_ptr() as u64, buffer.len() as u64)
}

/// Nanoseconds since the machine started.
pub fn uptime() -> u64 {
    syscall(SYSCALL_UPTIME, 0, 0) as u64
}

/// Facts about the system, or None if the kernel refused.
pub fn info() -> Option<SystemInfo> {
    let mut info = SystemInfo::default();
    let result = syscall(SYSCALL_SYSINFO, &raw mut info as u64, 0);
    (result == 0).then_some(info)
}

/// POWER_OFF or POWER_REBOOT. Only returns if it failed.
pub fn power(operation: u64) -> i64 {
    syscall(SYSCALL_POWER, operation, 0)
}

/// The mouse pointer, and whether a key waits; None if the kernel refused.
pub fn mouse() -> Option<MouseState> {
    let mut state = MouseState::default();
    let result = syscall(SYSCALL_MOUSE, &raw mut state as u64, 0);
    (result == 0).then_some(state)
}

/// End the program. The kernel reports the code and starts the shell again.
pub fn exit(code: i32) -> ! {
    syscall(SYSCALL_EXIT, code as u64, 0);
    loop {} // exit never returns; just in case, stop here
}
