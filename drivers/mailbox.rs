//! mailbox.rs — sending messages to the Raspberry Pi's GPU (PRD 0009 SCR-1)
//!
//! On a Pi, the GPU (VideoCore) runs its own firmware, and owns things the ARM
//! cores can't set up alone, like the HDMI output. To ask it something, we
//! write a "property message" into RAM and post the message's address in the
//! mailbox, a small hardware letterbox between the two processors:
//!
//! ```text
//! ARM:  write message in RAM -> clean caches -> post its address   (send)
//! GPU:  reads the message, does the work, writes the answers into it
//! ARM:  sees the same address come back -> invalidate caches -> read
//! ```
//!
//! A message is a list of 32-bit words: its size, a request code, then "tags"
//! (one per question: tag id, size of its value space, a code, the values),
//! and a 0 at the end. drivers/framebuffer.rs builds one.
//!
//! Why the cache work: our CPU may hold the message in its data cache, but the
//! GPU reads RAM directly. So before posting, we "clean" (write the cache back
//! to RAM); after the answer, we "invalidate" (drop our cached copy, so the
//! next read fetches the GPU's answer from RAM).
//!
//! Only built for BOARD=rpi4.
//!
//! Read next: drivers/framebuffer.rs.
//! Reference: github.com/raspberrypi/firmware/wiki ("Mailboxes", "Mailbox property interface").

use crate::board;
use crate::cpu::mmu::cache_clean_invalidate;
use crate::cpu::read_sysreg;
use crate::lib::mmio::Registers;

/// The message's second word: the request code (0), which the GPU replaces
/// with MAILBOX_SUCCESS or an error.
pub const MAILBOX_REQUEST: u32 = 0;
const MAILBOX_SUCCESS: u32 = 0x8000_0000;

// Mailbox registers, from board::MAILBOX_BASE.
const MAILBOX_READ: u64 = 0x00; // read: the oldest answer waiting for us
const MAILBOX_STATUS: u64 = 0x18; // status flags of our incoming mailbox
const MAILBOX_WRITE: u64 = 0x20; // write: post a message to the GPU
const STATUS_FULL: u32 = 1 << 31; // can't post: the GPU's mailbox is full
const STATUS_EMPTY: u32 = 1 << 30; // nothing to read

/// Messages are 16-byte aligned, so an address's low 4 bits are free: they
/// carry the channel number. Channel 8: "property tags, ARM to VideoCore".
const CHANNEL_PROPERTY: u32 = 8;

// SAFETY: the Pi's mailbox is at this address (board/rpi4.rs).
const MAILBOX: Registers = unsafe { Registers::new(board::MAILBOX_BASE) };

/// A message: 16-byte aligned, as the mailbox needs (see CHANNEL_PROPERTY).
#[repr(C, align(16))]
pub struct Message(pub [u32; MESSAGE_WORDS]);
pub const MESSAGE_WORDS: usize = 36;

/// Has a second passed since `start` (a system counter value)?
fn timed_out(start: u64) -> bool {
    read_sysreg!(cntpct_el0) - start > read_sysreg!(cntfrq_el0)
}

/// Send a property message and wait for the GPU's answer, written into the
/// same message. Ok if it worked; Err if the GPU didn't answer within a second
/// or reported an error.
pub fn call(message: &mut Message) -> Result<(), ()> {
    let address = message.0.as_ptr() as u64;
    let size = message.0[0] as u64;
    // The GPU sees our RAM at the same addresses (below 1 GiB).
    let letter = address as u32 | CHANNEL_PROPERTY;
    let start = read_sysreg!(cntpct_el0);

    cache_clean_invalidate(address, size); // the GPU must see what we wrote
    while MAILBOX.read32(MAILBOX_STATUS) & STATUS_FULL != 0 {
        if timed_out(start) {
            return Err(());
        }
    }
    MAILBOX.write32(MAILBOX_WRITE, letter);

    // Wait for our own letter to come back: that's the GPU saying "done".
    loop {
        while MAILBOX.read32(MAILBOX_STATUS) & STATUS_EMPTY != 0 {
            if timed_out(start) {
                return Err(());
            }
        }
        if MAILBOX.read32(MAILBOX_READ) == letter {
            break;
        }
    }
    // Drop any stale copy, so we read the GPU's answer. The GPU wrote RAM
    // behind the compiler's back, so read it with a volatile read too.
    cache_clean_invalidate(address, size);
    // SAFETY: reading our own message's second word.
    let code = unsafe { core::ptr::read_volatile(&message.0[1]) };
    if cfg!(kernel_test = "noscreen") {
        return Err(()); // test build (TST-17): pretend the GPU said no
    }
    if code == MAILBOX_SUCCESS { Ok(()) } else { Err(()) }
}
