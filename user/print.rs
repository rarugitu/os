//! print.rs — print! and println! for the shell
//!
//! The shell can't call the kernel's kprint!: it can't reach any kernel
//! function at all. Instead it uses the same formatting engine (`core::fmt`,
//! see kernel/console.rs) with an output that collects characters in a small
//! buffer and hands them to the kernel with the write system call.
//!
//! Why buffer? Every system call is a trip into the kernel and back, which
//! costs far more than storing a byte. Sending 64 characters at a time instead
//! of one makes printing much cheaper.
//!
//! Read next: user/shell.rs.

use core::fmt::{self, Write};

use crate::syscalls;

/// Print to the console, like Rust's own `print!`.
macro_rules! print {
    ($($argument:tt)*) => {
        $crate::print::print(format_args!($($argument)*))
    };
}

/// The same, plus a new line.
macro_rules! println {
    () => {
        print!("\n")
    };
    ($($argument:tt)*) => {{
        print!($($argument)*);
        print!("\n");
    }};
}

const PRINT_BUFFER_SIZE: usize = 64;

/// Characters collected so far.
struct PrintBuffer {
    bytes: [u8; PRINT_BUFFER_SIZE],
    used: usize,
}

impl PrintBuffer {
    /// Send everything collected so far to the console.
    fn flush(&mut self) {
        if self.used > 0 {
            syscalls::write(&self.bytes[..self.used]);
            self.used = 0;
        }
    }
}

/// The formatter hands us text piece by piece.
impl Write for PrintBuffer {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for &byte in text.as_bytes() {
            self.bytes[self.used] = byte;
            self.used += 1;
            if self.used == PRINT_BUFFER_SIZE {
                self.flush();
            }
        }
        Ok(())
    }
}

/// What print! calls.
pub fn print(arguments: fmt::Arguments) {
    let mut buffer = PrintBuffer { bytes: [0; PRINT_BUFFER_SIZE], used: 0 };
    let _ = buffer.write_fmt(arguments); // can't fail: write_str always says Ok
    buffer.flush(); // don't leave the last few characters waiting
}
