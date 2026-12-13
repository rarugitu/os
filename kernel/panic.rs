//! panic.rs — stop the machine when the kernel finds itself in an impossible state
//!
//! A "panic" is the kernel's last resort: something that must never happen did
//! happen (for example, the firmware call to power off returned). Going on
//! could corrupt more state and hide the real problem, so we print what we know
//! and halt (EXC-4).
//!
//! In Rust, `panic!("...")` is how code says this, and the compiler also
//! inserts panics of its own: indexing past the end of an array, say, panics
//! instead of silently reading whatever lies beyond (one of Rust's safety
//! guarantees). With no operating system below us, the compiler needs to be
//! told what a panic does: that's the function marked `#[panic_handler]` below.
//! Rust tells it where the panic happened (file and line), so there's no need
//! to look up an address, as the C version of Heniek had to.
//!
//! Read next: board/qemu_virt.rs.

use core::panic::PanicInfo;

use crate::cpu::halt;
use crate::drivers::screen::{self, Colour};

#[panic_handler]
fn panic(info: &PanicInfo) -> ! {
    screen::set_colour(Colour::Error); // red on the screen (SCR-11)
    kprint!("\n*** KERNEL PANIC: {} ***\n", info.message());
    if let Some(location) = info.location() {
        kprint!("  at {}:{}\n", location.file(), location.line());
    }
    kprint!("System halted.\n");
    halt();
}
