//! uart.rs — driver for the ARM PL011 UART (the serial console)
//!
//! A UART (Universal Asynchronous Receiver/Transmitter) sends bytes one bit at
//! a time over a wire, and receives them the same way. It's how Heniek talks to
//! you: every character you see and type travels through it. QEMU's "virt"
//! machine and the Raspberry Pi both contain an ARM "PL011" UART, so one driver
//! serves both; only the address and the input clock differ (UART_BASE and
//! UART_CLOCK in board/<name>.rs).
//!
//! The UART is controlled through "memory-mapped registers": special addresses
//! where reads and writes go to the device instead of to RAM (lib/mmio.rs).
//! Writing a byte to the Data Register sends it down the wire.
//!
//! We use "polling" (UART-3): before sending, we keep checking until the
//! transmit queue (FIFO, "first in, first out" buffer) has room; before
//! receiving, we check whether a byte is there. That wastes CPU time compared
//! to interrupts, but it's far simpler to understand.
//!
//! Read next: kernel/console.rs, which builds kprint! on putc().
//! Reference: ARM PrimeCell UART (PL011) Technical Reference Manual, r1p5,
//!            chapter 3 "Programmers Model".

use crate::board;
use crate::lib::mmio::Registers;

// Register offsets from board::UART_BASE (PL011 TRM, table 3-1).
const UART_DR: u64 = 0x00; // Data Register: write to send, read to receive
const UART_FR: u64 = 0x18; // Flag Register: is the UART busy? full? empty?
const UART_IBRD: u64 = 0x24; // Integer Baud Rate Divisor
const UART_FBRD: u64 = 0x28; // Fractional Baud Rate Divisor
const UART_LCRH: u64 = 0x2c; // Line Control: data bits, parity, FIFOs
const UART_CR: u64 = 0x30; // Control Register: on/off, transmit/receive enable
const UART_IMSC: u64 = 0x38; // Interrupt Mask: which interrupts are enabled
const UART_ICR: u64 = 0x44; // Interrupt Clear

// Flag Register bits.
const UART_FR_BUSY: u32 = 1 << 3; // still sending: the last byte hasn't left yet
const UART_FR_RXFE: u32 = 1 << 4; // Receive FIFO Empty: nothing to read yet
const UART_FR_TXFF: u32 = 1 << 5; // Transmit FIFO Full: wait before sending more

// Line Control bits.
const UART_LCRH_FEN: u32 = 1 << 4; // enable the FIFOs
const UART_LCRH_WLEN_8: u32 = 3 << 5; // 8 data bits per character

// Control Register bits.
const UART_CR_UARTEN: u32 = 1 << 0; // UART on
const UART_CR_TXE: u32 = 1 << 8; // transmitter on
const UART_CR_RXE: u32 = 1 << 9; // receiver on

const UART_ICR_ALL: u32 = 0x7ff; // writing these bits clears every pending interrupt
const BAUD_RATE: u64 = 115_200;

// SAFETY: every board file puts its PL011's address in UART_BASE.
const UART: Registers = unsafe { Registers::new(board::UART_BASE) };

/// Set up the UART: 115200 baud, 8 data bits, no parity, 1 stop bit ("8N1").
pub fn init() {
    // 1. Let anything the firmware was still sending finish, then turn the
    //    UART off while we change its settings (the PL011 manual's order).
    while UART.read32(UART_FR) & UART_FR_BUSY != 0 {}
    UART.write32(UART_CR, 0);

    // 2. Set the baud rate (bits per second). The UART divides its input clock
    //    by 16 * divisor, and the divisor has a 6-bit fraction:
    //        divisor = clock / (16 * baud)
    //    Working in 1/64ths to keep the fraction, with rounding:
    //        divisor_x64 = (4 * clock + baud / 2) / baud
    //    e.g. 48 MHz / (16 * 115200) = 26.04 -> IBRD = 26, FBRD = 3.
    let divisor_x64 = ((4 * board::UART_CLOCK + BAUD_RATE / 2) / BAUD_RATE) as u32;
    UART.write32(UART_IBRD, divisor_x64 >> 6); // whole part
    UART.write32(UART_FBRD, divisor_x64 & 0x3f); // fraction, in 64ths

    // 3. 8 data bits, no parity, 1 stop bit, FIFOs on (UART-5).
    UART.write32(UART_LCRH, UART_LCRH_WLEN_8 | UART_LCRH_FEN);

    // 4. We poll, so mask (disable) every UART interrupt and clear any pending one.
    UART.write32(UART_IMSC, 0);
    UART.write32(UART_ICR, UART_ICR_ALL);

    // 5. Turn it back on, with both directions enabled.
    UART.write32(UART_CR, UART_CR_UARTEN | UART_CR_TXE | UART_CR_RXE);
}

/// Send one raw byte: wait for room in the transmit FIFO, then write it.
fn send_byte(byte: u8) {
    while UART.read32(UART_FR) & UART_FR_TXFF != 0 {
        // FIFO full: keep waiting ("busy-waiting")
    }
    UART.write32(UART_DR, byte as u32);
}

/// Send one character. Terminals need "carriage return" (go to column 0) plus
/// "line feed" (go down a line). Our strings only contain '\n', so add the '\r'
/// (UART-4).
pub fn putc(byte: u8) {
    if byte == b'\n' {
        send_byte(b'\r');
    }
    send_byte(byte);
}

/// A byte if one has already arrived, otherwise `None` without waiting (UART-6).
pub fn try_getc() -> Option<u8> {
    if !has_input() {
        return None; // receive FIFO empty: nothing to read
    }
    // The low 8 bits are the byte; the bits above are error flags we ignore.
    Some(UART.read32(UART_DR) as u8)
}

/// Has a byte arrived? (It stays there for try_getc.)
pub fn has_input() -> bool {
    UART.read32(UART_FR) & UART_FR_RXFE == 0
}
