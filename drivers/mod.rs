//! drivers/mod.rs — the list of device drivers
//!
//! A driver is the code that knows how to operate one kind of device. Drivers
//! take their addresses from the board (board/<name>.rs), so the same driver
//! works on every machine that has the same device. See drivers/README.md for
//! what each one does and a suggested reading order.
//!
//! Read next: drivers/uart.rs.

pub mod framebuffer;
pub mod gic;
pub mod hid;
pub mod pci;
pub mod screen;
pub mod timer;
pub mod uart;
pub mod usb;
pub mod xhci;

// Only the Raspberry Pi has a GPU mailbox and a Broadcom watchdog.
#[cfg(board = "rpi4")]
pub mod mailbox;
#[cfg(board = "rpi4")]
pub mod watchdog;
