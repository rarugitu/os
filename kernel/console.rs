//! console.rs — kprint!: the kernel's print, on every console; and input
//!
//! Connects Rust's formatting machinery (`core::fmt`, the same engine behind
//! `format!` and `println!` in ordinary Rust programs) to the consoles: every
//! character goes to the serial port (`uart::putc`) and to the screen
//! (`screen::putc`), so both always show the same text (PRD 0009 SCR-5). On a
//! machine without a screen, `screen::putc` does nothing.
//!
//! How `kprint!("x={}\n", x)` works:
//!   1. `format_args!` (built into the compiler) checks the format string
//!      against the arguments while compiling, and packs them into a
//!      `fmt::Arguments` value: no text is made yet.
//!   2. `print()` hands that to `fmt::write`, which walks the format and calls
//!      our `write_str` with each piece of text, digits included.
//!   3. `write_str` sends every byte to `putc`.
//! Format specs we use: `{}` (a value), `{:x}` (hex), `{:08x}` (hex, padded
//! with zeros to 8), `{:<16}` (padded with spaces on the right), `{:#x}` (with 0x).
//!
//! Input comes from the serial port and from USB keyboards, whichever has
//! something (PRD 0010 HID-1); `usb::poll()` also handles the USB controller's
//! news (devices plugged in, mouse moves) while we wait. ("k" for kernel: it's
//! the kernel's own print, separate from the shell's `println!`, which has to go
//! through system calls.)
//!
//! Read next: kernel/panic.rs.

use core::fmt::{self, Write};

use crate::drivers::{hid, screen, uart, usb};
use crate::idle;
use crate::lib::global::Global;

/// Print to every console, like `print!`. A macro rather than a function so
/// it can take any number of arguments, checked while compiling. Defined
/// here, before the other modules (see kernel/main.rs), so all of them can use it.
macro_rules! kprint {
    ($($argument:tt)*) => {
        $crate::console::print(format_args!($($argument)*))
    };
}

/// Was the last character a '\n'?
static AT_LINE_START: Global<bool> = Global::new(true);

/// Send one character to every console: the serial port and the screen.
pub fn putc(byte: u8) {
    uart::putc(byte);
    screen::putc(byte);
    AT_LINE_START.set(byte == b'\n');
}

/// Make sure what's printed next starts on a line of its own.
pub fn start_line() {
    if !AT_LINE_START.get() {
        putc(b'\n'); // e.g. after the shell's "> " prompt
    }
}

/// The console as a `fmt::Write`: the one method the formatter needs.
struct Console;

impl Write for Console {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        text.bytes().for_each(putc);
        Ok(())
    }
}

/// What kprint! calls.
pub fn print(arguments: fmt::Arguments) {
    // Writing to the console can't fail, so the Result is always Ok.
    let _ = Console.write_fmt(arguments);
}

/// Keys taken from the UART or the keyboard before anyone asked for them: the
/// tick does that while a program runs, to look for Ctrl+C among them
/// (`take_ctrl_c`). The rest wait here, in order, for the program.
const QUEUE_SIZE: usize = 64;
const CTRL_C: u8 = 0x03;

struct Queue {
    keys: [u8; QUEUE_SIZE],
    count: usize,
}
static QUEUE: Global<Queue> = Global::new(Queue { keys: [0; QUEUE_SIZE], count: 0 });

/// One key straight from the hardware, if one was typed.
fn read_hardware() -> Option<u8> {
    uart::try_getc().or_else(|| {
        usb::poll();
        hid::getc()
    })
}

/// A typed character from any console, or None if none is waiting.
pub fn try_getc() -> Option<u8> {
    let queued = QUEUE.with(|queue| {
        if queue.count == 0 {
            return None;
        }
        let key = queue.keys[0];
        queue.keys.copy_within(1..queue.count, 0); // move the rest up: a few bytes, rarely
        queue.count -= 1;
        Some(key)
    });
    queued.or_else(read_hardware)
}

/// Wait for a typed character.
pub fn getc() -> u8 {
    loop {
        if let Some(key) = try_getc() {
            return key;
        }
        idle::cpu_idle(); // nothing typed yet: sleep 1 ms, then look again (IDLE-2)
    }
}

/// Is a key waiting? (Looks without taking it.)
pub fn key_waiting() -> bool {
    usb::poll();
    QUEUE.with(|queue| queue.count > 0) || uart::has_input() || hid::key_waiting()
}

/// For the tick (kernel/idle.rs): was Ctrl+C typed? Takes only the Ctrl+C;
/// other keys typed meanwhile stay queued for the program (PRD 0011 BRK-2).
pub fn take_ctrl_c() -> bool {
    let mut found = false;
    while QUEUE.with(|queue| queue.count) < QUEUE_SIZE {
        let Some(key) = read_hardware() else { break };
        if key == CTRL_C {
            found = true; // only this one goes; the keys around it stay
        } else {
            QUEUE.with(|queue| {
                queue.keys[queue.count] = key;
                queue.count += 1;
            });
        }
    }
    found
}
