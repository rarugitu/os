//! usb.rs — USB devices: finding, setting up and listening to them (PRD 0010)
//!
//! (Placeholder while the USB stack is ported: no USB yet.)
//! The kernel calls these three in order: find_controller() at boot, before the
//! MMU is on; init() once the MMU is on; then poll() whenever it waits for input.

pub fn find_controller() {}
pub fn init() {}
pub fn poll() {}
