//! mmio.rs — reading and writing a device's registers ("memory-mapped I/O")
//!
//! A device such as the UART is controlled through "registers" that sit at
//! fixed addresses: reading or writing there talks to the device instead of RAM.
//! Two things make that different from ordinary memory:
//!
//!   1. Every access must really happen, exactly once and in program order. A
//!      compiler normally removes a read whose result it already knows, or merges
//!      two writes into one; for a device that would be wrong (reading the UART's
//!      data register TAKES a byte out of it). `read_volatile` and
//!      `write_volatile` forbid those optimizations, like C's `volatile`.
//!   2. The address is just a number that we know from a datasheet. Rust can't
//!      check that something is really there, so making a `Registers` is
//!      `unsafe`: whoever writes `Registers::new(address)` promises that it is
//!      the start of a device's registers. After that, every read and write is
//!      an ordinary (safe) method call.
//!
//! Example (drivers/uart.rs):
//!
//! ```text
//! const UART: Registers = unsafe { Registers::new(board::UART_BASE) };
//! UART.write32(UART_DR, byte as u32);   // send a byte
//! ```
//!
//! Read next: cpu/mod.rs.

/// A block of device registers, starting at `base`.
#[derive(Clone, Copy)]
pub struct Registers {
    base: u64,
}

impl Registers {
    /// The registers at `base`.
    ///
    /// # Safety
    /// `base` must be where a device's registers are (and, once the MMU is on,
    /// mapped as device memory), and the offsets used with it must be ones that
    /// device defines.
    pub const unsafe fn new(base: u64) -> Self {
        Registers { base }
    }

    /// Where these registers start.
    pub const fn base(&self) -> u64 {
        self.base
    }

    /// Read the 32-bit register `offset` bytes from the start.
    pub fn read32(&self, offset: u64) -> u32 {
        // SAFETY: promised by `new`.
        unsafe { core::ptr::read_volatile((self.base + offset) as *const u32) }
    }

    /// Write the 32-bit register `offset` bytes from the start.
    pub fn write32(&self, offset: u64, value: u32) {
        // SAFETY: promised by `new`.
        unsafe { core::ptr::write_volatile((self.base + offset) as *mut u32, value) }
    }

    /// The same for 64-bit registers.
    pub fn read64(&self, offset: u64) -> u64 {
        // SAFETY: promised by `new`.
        unsafe { core::ptr::read_volatile((self.base + offset) as *const u64) }
    }

    pub fn write64(&self, offset: u64, value: u64) {
        // SAFETY: promised by `new`.
        unsafe { core::ptr::write_volatile((self.base + offset) as *mut u64, value) }
    }

    /// And for 8-bit ones (the GIC's priority bytes).
    pub fn write8(&self, offset: u64, value: u8) {
        // SAFETY: promised by `new`.
        unsafe { core::ptr::write_volatile((self.base + offset) as *mut u8, value) }
    }

    /// Read-modify-write: set the bits in `bits` (`|=` in C).
    pub fn set_bits32(&self, offset: u64, bits: u32) {
        self.write32(offset, self.read32(offset) | bits);
    }
}
