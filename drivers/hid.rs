//! hid.rs — keyboards, mice and tablets (PRD 0010 HID-1 to HID-7)
//!
//! (Placeholder while the USB stack is ported: no keyboard or mouse yet.)

/// The pointer: is there a mouse or tablet, where is it, which buttons are
/// down (bit 0 left, 1 right, 2 middle, as USB numbers them).
#[derive(Clone, Copy, Default)]
pub struct Pointer {
    pub present: bool,
    pub x: i32,
    pub y: i32,
    pub buttons: u32,
}

/// The next character typed on a USB keyboard, if there is one.
pub fn getc() -> Option<u8> {
    None
}

pub fn key_waiting() -> bool {
    false
}

pub fn pointer() -> Pointer {
    Pointer::default()
}
