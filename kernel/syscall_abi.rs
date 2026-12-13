//! syscall_abi.rs — the contract between the kernel and user programs
//!
//! An "ABI" (Application Binary Interface) is an agreement about how two
//! separately built programs talk to each other: which numbers mean what, and
//! how structures are laid out in memory. This file is that agreement between
//! Heniek's kernel and the shell. It's the ONLY kernel file that user code
//! (user/) includes, and it contains only plain definitions: no kernel
//! functions or variables.
//!
//! The shell is a separate user-mode program. It reaches the kernel with the
//! `svc` instruction: the call number goes in register x8, arguments in
//! x0..x5, and the result comes back in x0 (PRD 0005).
//!
//! Both programs compile this same file, so they can't disagree. `repr(C)`
//! keeps the structures' fields in the order written, with C's alignment
//! rules, so the bytes the kernel writes are the bytes the shell reads.

// Not every program uses every item: the shell never answers a system call.
#![allow(dead_code)]

// System-call numbers (PRD 0005, SYS-1 .. SYS-6).
pub const SYSCALL_EXIT: u64 = 0;
pub const SYSCALL_WRITE: u64 = 1;
pub const SYSCALL_READ: u64 = 2;
pub const SYSCALL_UPTIME: u64 = 3;
pub const SYSCALL_SYSINFO: u64 = 4;
pub const SYSCALL_POWER: u64 = 5;
pub const SYSCALL_MOUSE: u64 = 6; // PRD 0010 HID-5

// Error codes: system calls return a negative number when they fail.
pub const ERROR_FAULT: i64 = -1; // a pointer argument points outside the program's memory
pub const ERROR_INVALID: i64 = -2; // an argument has an invalid value
pub const ERROR_NOSYS: i64 = -3; // no system call with that number exists

// Operations for the power system call.
pub const POWER_OFF: u64 = 0;
pub const POWER_REBOOT: u64 = 1;

/// What the sysinfo system call reports, for the shell's `info` command.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SystemInfo {
    pub midr: u64,           // MIDR_EL1: which CPU model this is
    pub timer_hz: u64,       // system counter frequency (CNTFRQ_EL0)
    pub kernel_base: u64,    // where the kernel image starts in memory
    pub kernel_size: u64,    // memory used by the kernel: code, data and stacks, in bytes
    pub user_base: u64,      // where the user program lives
    pub user_size: u64,      // size of the user program's memory area
    pub uart_base: u64,      // address of the serial port's registers (kernel-only!)
    pub caller_el: u32,      // Exception Level of the program asking
    pub kernel_el: u32,      // Exception Level of the kernel
    pub screen_width: u32,   // the screen in pixels (32 bits each), or 0 if none
    pub screen_height: u32,
    pub screen_columns: u32, // the screen in characters
    pub screen_rows: u32,
    pub sleeps: u32,         // 1 if the CPU sleeps when idle (PRD 0011), 0 if it polls
    pub idle_permille: u32,  // time asleep since boot, in tenths of a percent
}

/// What mouse(state) fills in (PRD 0010 HID-5).
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct MouseState {
    pub x: i32,           // the pointer, in screen pixels (0, 0 is top left)
    pub y: i32,
    pub buttons: u32,     // bit 0 left, bit 1 right, bit 2 middle: 1 = held
    pub present: u32,     // 1 if a mouse or tablet is plugged in
    pub key_waiting: u32, // 1 if a key was typed and not read yet
}
