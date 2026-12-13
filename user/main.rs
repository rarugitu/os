//! main.rs — the shell program's root file, and where it begins
//!
//! The shell is a separate program from the kernel: built on its own
//! (`rustc ... user/main.rs`), linked to run at the user memory address by
//! user/user.ld, and glued into the kernel image as raw bytes
//! (kernel/user_loader.rs). Because it is a separate program, it can't call
//! a kernel function even by mistake: the kernel's code simply isn't part of
//! it (PRD 0005 USR-1, 0003 BLD-5). Its only way in is a system call.
//!
//! The kernel jumps to `_user_start` below, at EL0, with the stack pointer
//! already set to the top of user memory and every register zeroed
//! (cpu/usermode.rs). In programs on a normal OS this job belongs to "crt0" (C
//! RunTime zero): get things ready, call main(), and exit when main() returns.
//! Ours is tiny, because the kernel already zeroed .bss for us
//! (kernel/user_loader.rs). user/user.ld puts it first, at the very start of
//! user memory, which is exactly where the kernel jumps.
//!
//! Read next: user/syscalls.rs, how the shell calls the kernel.

#![no_std]
#![no_main]

// First, so its print! and println! macros can be used by the modules after it.
#[macro_use]
mod print;

mod commands;
mod shell;
#[path = "../kernel/syscall_abi.rs"]
mod syscall_abi;
mod syscalls;

/// Where the shell begins. `link_section` puts it in .text.start, which
/// user/user.ld places at the very start; `no_mangle` keeps its name exactly
/// `_user_start`, the program's entry point.
#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.start")]
pub extern "C" fn _user_start() -> ! {
    shell::main(); // run the shell (it never returns)
}

/// What happens if the shell's own code panics (say, an index past the end of
/// an array): report it and end the program. The kernel prints the exit code
/// and starts a fresh shell.
#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    println!("shell panic: {}", info.message());
    syscalls::exit(1);
}
