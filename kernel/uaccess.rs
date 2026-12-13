//! uaccess.rs — touching user memory safely
//!
//! When the shell makes a system call like "write these 20 bytes from address
//! A", A is just a number the program chose. It might point into the kernel, at
//! a device, or nowhere. If the kernel used it blindly, a program could trick
//! the kernel into reading or overwriting kernel memory on its behalf, which
//! would undo all of the MMU's protection.
//!
//! So the rule (CHK-3) is: the kernel never uses a pointer from user space
//! directly. Every one goes through `user_range_ok()`, and data is copied in and
//! out with `copy_from_user()` / `copy_to_user()`, which check first.
//!
//! Why is this our job and not the MMU's? The MMU stops EL0 from touching
//! kernel memory, but the kernel runs at EL1 and is allowed everywhere. Newer
//! CPUs (ARMv8.1) have a feature called PAN, "Privileged Access Never", that
//! helps here; our Cortex-A72 doesn't, so these checks are the only guard.
//! That's why every user-memory access lives in this one small file: it's easy
//! to review. It is also where the kernel's `unsafe` for user memory lives:
//! Rust can't know that a number from a program is a valid place to copy to,
//! so we check it ourselves, here, and nowhere else.
//!
//! Read next: kernel/syscall.rs, which uses these functions.

use crate::cpu::mmu::{user_base, USER_MEMORY_SIZE};
use crate::syscall_abi::ERROR_FAULT;

/// Is [address, address + length) entirely inside the user program's memory? (CHK-1)
pub fn user_range_ok(address: u64, length: u64) -> bool {
    let start = user_base();
    let end = start + USER_MEMORY_SIZE;
    if address < start || address > end {
        return false; // starts outside user memory
    }
    // Written as a subtraction on purpose: "address + length > end" could
    // overflow and wrap around to a small number, letting a huge length
    // through. "end - address" can't overflow, because address <= end.
    length <= end - address
}

/// Copy `destination.len()` bytes from user memory at `user_source` (CHK-2).
pub fn copy_from_user(destination: &mut [u8], user_source: u64) -> Result<(), i64> {
    if !user_range_ok(user_source, destination.len() as u64) {
        return Err(ERROR_FAULT);
    }
    // SAFETY: the whole range is inside user memory, which is always mapped
    // and never overlaps the kernel's own memory.
    let source = unsafe { core::slice::from_raw_parts(user_source as *const u8, destination.len()) };
    destination.copy_from_slice(source);
    Ok(())
}

/// Copy `source` into user memory at `user_destination` (CHK-2).
pub fn copy_to_user(user_destination: u64, source: &[u8]) -> Result<(), i64> {
    if !user_range_ok(user_destination, source.len() as u64) {
        return Err(ERROR_FAULT);
    }
    // SAFETY: as in copy_from_user.
    let destination =
        unsafe { core::slice::from_raw_parts_mut(user_destination as *mut u8, source.len()) };
    destination.copy_from_slice(source);
    Ok(())
}

/// Copy a `repr(C)` structure into user memory, as its bytes.
pub fn copy_struct_to_user<T: Copy>(user_destination: u64, value: &T) -> Result<(), i64> {
    // SAFETY: any T can be viewed as size_of::<T>() bytes for reading. The
    // ABI structures (kernel/syscall_abi.rs) have no padding to leak.
    let bytes = unsafe {
        core::slice::from_raw_parts(value as *const T as *const u8, core::mem::size_of::<T>())
    };
    copy_to_user(user_destination, bytes)
}
