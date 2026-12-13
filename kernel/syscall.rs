//! syscall.rs — carrying out system calls for the user program
//!
//! A system call arrives as a trap frame (cpu/usermode.rs): the program put the
//! call number in x8 and up to six arguments in x0..x5, then executed `svc #0`.
//! `dispatch()` looks at x8, does the work, and writes the result into the
//! frame's x0, which is where the program will find it once we return to it.
//! The numbers and structures are defined in kernel/syscall_abi.rs, the
//! contract both sides compile.
//!
//! Every argument is untrusted. Numbers may be nonsense, and pointers may point
//! at kernel memory. That's why all user memory is accessed only through
//! kernel/uaccess.rs, and why bad arguments produce an error code instead of a
//! crash (SYS-7, CHK-1..3).
//!
//! Read next: kernel/uaccess.rs.

use crate::board;
use crate::console;
use crate::cpu::exceptions::TrapFrame;
use crate::cpu::mmu::{self, USER_MEMORY_SIZE};
use crate::cpu::{current_el, read_sysreg};
use crate::drivers::{hid, screen};
use crate::idle;
use crate::lib::global::Global;
use crate::syscall_abi::*;
use crate::uaccess::{copy_from_user, copy_struct_to_user, copy_to_user, user_range_ok};
use crate::user_loader;

const NANOSECONDS_PER_SECOND: u64 = 1_000_000_000;

/// Data moves between user and kernel memory through a small buffer on the
/// kernel stack, in chunks of this size.
const CHUNK_SIZE: usize = 256;

/// write(buffer, length): print bytes from user memory (SYS-2).
fn write(user_buffer: u64, length: u64) -> Result<i64, i64> {
    if !user_range_ok(user_buffer, length) {
        return Err(ERROR_FAULT); // check everything before printing anything
    }
    let mut chunk = [0u8; CHUNK_SIZE];
    for done in (0..length).step_by(CHUNK_SIZE) {
        let n = (length - done).min(CHUNK_SIZE as u64) as usize;
        // Copy first, then use: the kernel works on its own copy.
        copy_from_user(&mut chunk[..n], user_buffer + done)?;
        chunk[..n].iter().copied().for_each(console::putc); // serial port and screen
    }
    Ok(length as i64)
}

/// read(buffer, length): wait for the first byte, then take what's already there (SYS-3).
fn read(user_buffer: u64, length: u64) -> Result<i64, i64> {
    if !user_range_ok(user_buffer, length) {
        return Err(ERROR_FAULT); // fail before waiting for input
    }
    if length == 0 {
        return Ok(0);
    }
    let mut chunk = [0u8; CHUNK_SIZE];
    let wanted = (length as usize).min(CHUNK_SIZE);
    chunk[0] = console::getc(); // serial port or USB keyboard
    let mut count = 1;
    while count < wanted {
        let Some(key) = console::try_getc() else { break }; // nothing more waiting
        chunk[count] = key;
        count += 1;
    }
    copy_to_user(user_buffer, &chunk[..count])?;
    Ok(count as i64)
}

/// uptime(): nanoseconds since boot (SYS-4). The counter ticks at CNTFRQ_EL0
/// ticks per second. To avoid overflowing 64 bits, convert whole seconds and
/// the remainder separately: ticks * 1e9 overflows after a few minutes.
fn uptime() -> i64 {
    let ticks = read_sysreg!(cntpct_el0) - crate::boot_ticks();
    let frequency = read_sysreg!(cntfrq_el0);
    let seconds = ticks / frequency;
    let remainder = ticks % frequency;
    (seconds * NANOSECONDS_PER_SECOND + remainder * NANOSECONDS_PER_SECOND / frequency) as i64
}

/// sysinfo(info): fill in a SystemInfo in user memory (SYS-5).
fn sysinfo(frame: &TrapFrame, user_info: u64) -> Result<i64, i64> {
    let screen = screen::size();
    let info = SystemInfo {
        midr: read_sysreg!(midr_el1),
        timer_hz: read_sysreg!(cntfrq_el0),
        kernel_base: mmu::kernel_start(),
        kernel_size: mmu::kernel_end() - mmu::kernel_start(),
        user_base: mmu::user_base(),
        user_size: USER_MEMORY_SIZE,
        uart_base: board::UART_BASE,
        // EL0 can't read CurrentEL, but the kernel knows where the call came
        // from: it's in the saved program state (SPSR).
        caller_el: frame.exception_level(),
        kernel_el: current_el(),
        screen_width: screen.map_or(0, |size| size.width), // all 0 without a screen
        screen_height: screen.map_or(0, |size| size.height),
        screen_columns: screen.map_or(0, |size| size.columns),
        screen_rows: screen.map_or(0, |size| size.rows),
        sleeps: idle::can_sleep() as u32,
        idle_permille: idle::permille(),
    };
    copy_struct_to_user(user_info, &info)?;
    Ok(0)
}

/// power(operation): switch off or restart the machine (SYS-6).
fn power(operation: u64) -> Result<i64, i64> {
    match operation {
        POWER_OFF => board::power_off(),
        POWER_REBOOT => board::reset(),
        _ => Err(ERROR_INVALID),
    }
}

/// mouse(state): where the pointer is, and whether a key is waiting (PRD 0010
/// HID-5). It returns when something changed since the last call, or after
/// 100 ms: so the `mouse` command, which asks over and over, mostly sleeps
/// (PRD 0011 IDLE-3).
const MOUSE_WAIT_DIVISOR: u64 = 10; // a tenth of a second

fn read_mouse() -> MouseState {
    let key_waiting = console::key_waiting(); // also polls USB: news first
    let pointer = hid::pointer();
    MouseState {
        x: pointer.x,
        y: pointer.y,
        buttons: pointer.buttons,
        present: pointer.present as u32,
        key_waiting: key_waiting as u32,
    }
}

/// What the previous mouse call returned.
static LAST_MOUSE: Global<MouseState> =
    Global::new(MouseState { x: 0, y: 0, buttons: 0, present: 0, key_waiting: 0 });

fn mouse(user_state: u64) -> Result<i64, i64> {
    let give_up = read_sysreg!(cntpct_el0) + read_sysreg!(cntfrq_el0) / MOUSE_WAIT_DIVISOR;
    let mut state = read_mouse();
    while state == LAST_MOUSE.get() && read_sysreg!(cntpct_el0) < give_up {
        idle::cpu_idle();
        state = read_mouse();
    }
    LAST_MOUSE.set(state);
    copy_struct_to_user(user_state, &state)?;
    Ok(0)
}

/// Carry out the system call described by the frame; the result goes in x0.
pub fn dispatch(frame: &mut TrapFrame) {
    let number = frame.x[8];
    let (arg0, arg1) = (frame.x[0], frame.x[1]);

    let result = match number {
        SYSCALL_EXIT => user_loader::program_exited(arg0 as i32), // never returns
        SYSCALL_WRITE => write(arg0, arg1),
        SYSCALL_READ => read(arg0, arg1),
        SYSCALL_UPTIME => Ok(uptime()),
        SYSCALL_SYSINFO => sysinfo(frame, arg0),
        SYSCALL_POWER => power(arg0),
        SYSCALL_MOUSE => mouse(arg0),
        _ => Err(ERROR_NOSYS), // no such system call: the program keeps running (SYS-7)
    };
    // Success and failure both travel in x0: a failure as a negative number.
    let value = match result {
        Ok(value) | Err(value) => value,
    };
    frame.x[0] = value as u64; // the program finds the result in x0
}
