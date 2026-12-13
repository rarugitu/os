//! framebuffer.rs — where the screen's pixels go (PRD 0009 SCR-2, PAR-4)
//!
//! A framebuffer is memory where each 32-bit word is one pixel on the screen,
//! line after line. Something else (the Pi's GPU, or a VM's virtual graphics
//! card) keeps sending it to the display. `find()` finds out where it is and how
//! it's laid out; drivers/screen.rs draws into it. Two ways to get one, chosen
//! by the board file (board::SCREEN):
//!
//!   Mailbox (Raspberry Pi 4): ask the GPU firmware. First "how big is the
//!     monitor?", then one message that sets the size, 32 bits per pixel and the
//!     colour order, allocates the buffer and asks for the line length
//!     ("pitch"). See drivers/mailbox.rs for how messages go.
//!
//!   BootInfo (Parallels, QEMU started through UEFI): the EFI loader already
//!     asked the UEFI firmware (its Graphics Output Protocol) and wrote the
//!     answer into the boot info record.
//!
//! Either way the result is the same `Framebuffer`, and from there on
//! drivers/screen.rs doesn't care where it came from.
//!
//! Read next: drivers/screen.rs.

use crate::board::{self, ScreenSource};
use crate::boot_info::{self, PIXELS_BGRX, PIXELS_RGBX};

#[derive(Clone, Copy)]
pub struct Framebuffer {
    pub pixels: *mut u32,      // the top-left pixel
    pub size: u64,             // bytes, for the page tables
    pub width: u32,            // visible pixels per line
    pub height: u32,           // visible lines
    pub pixels_per_line: u32,  // from one line to the next: can be more than width
    pub red_in_low_byte: bool, // true: byte 0 of a pixel is red (RGBX); false: blue (BGRX)
}

/// Find the board's framebuffer. `Err(Some(reason))` if there is none, or
/// `Err(None)` if this boot simply has no screen source, like QEMU's `make
/// run`: then nothing is reported (SCR-8).
pub fn find() -> Result<Framebuffer, Option<&'static str>> {
    match board::SCREEN {
        Some(ScreenSource::BootInfo) => from_boot_info(),
        Some(ScreenSource::Mailbox) => from_mailbox(),
        None => Err(None),
    }
}

/// From the EFI loader's boot info record.
fn from_boot_info() -> Result<Framebuffer, Option<&'static str>> {
    // Not started through the EFI loader: serial only, quietly (SCR-8).
    let info = boot_info::get().ok_or(None)?;
    if info.pixel_format != PIXELS_RGBX && info.pixel_format != PIXELS_BGRX {
        return Err(Some("the firmware has no framebuffer")); // PAR-5
    }
    Ok(Framebuffer {
        pixels: info.framebuffer as *mut u32,
        size: info.framebuffer_size,
        width: info.width,
        height: info.height,
        pixels_per_line: info.pixels_per_line,
        red_in_low_byte: info.pixel_format == PIXELS_RGBX,
    })
}

#[cfg(not(board = "rpi4"))]
fn from_mailbox() -> Result<Framebuffer, Option<&'static str>> {
    Err(None) // only the Pi has a GPU mailbox
}

#[cfg(board = "rpi4")]
fn from_mailbox() -> Result<Framebuffer, Option<&'static str>> {
    mailbox_screen::find()
}

/// Asking the Pi's GPU for a screen.
#[cfg(board = "rpi4")]
mod mailbox_screen {
    use super::Framebuffer;
    use crate::drivers::mailbox::{self, MAILBOX_REQUEST, MESSAGE_WORDS, Message};
    use crate::lib::global::Global;

    const BITS_PER_PIXEL: u32 = 32;

    // Property tags (the questions we ask the GPU firmware).
    const TAG_GET_PHYSICAL_SIZE: u32 = 0x0004_0003; // the monitor's mode: width, height
    const TAG_SET_PHYSICAL_SIZE: u32 = 0x0004_8003; // the size sent to the monitor
    const TAG_SET_VIRTUAL_SIZE: u32 = 0x0004_8004; // the size of the buffer we draw into
    const TAG_SET_DEPTH: u32 = 0x0004_8005; // bits per pixel
    const TAG_SET_PIXEL_ORDER: u32 = 0x0004_8006; // 0: BGR, 1: RGB
    const TAG_ALLOCATE_BUFFER: u32 = 0x0004_0001; // in: alignment; out: address, size
    const TAG_GET_PITCH: u32 = 0x0004_0008; // bytes per line
    const TAG_END: u32 = 0;

    /// "RGB": a pixel's bytes in memory are red, green, blue, unused (byte 0 is
    /// red). That's how QEMU's Pi emulation reads them; a real Pi is still to
    /// be checked (PRD 0009 V4).
    const PIXEL_ORDER_RGB: u32 = 1;

    const BUFFER_ALIGNMENT: u32 = 4096; // ask for a page-aligned framebuffer
    const BUS_TO_ARM_MASK: u32 = 0x3fff_ffff; // GPU "bus" address to ARM address: drop the top 2 bits
    const DEFAULT_WIDTH: u32 = 1280; // when the monitor reports no mode (D3)
    const DEFAULT_HEIGHT: u32 = 720;

    /// One message buffer, reused for both questions. A static, not on the
    /// stack: the GPU must find it at an address below 1 GiB, in RAM it shares.
    static MESSAGE: Global<Message> = Global::new(Message([0; MESSAGE_WORDS]));

    /// A message being built: the words, and how many are used so far.
    struct Builder<'a> {
        words: &'a mut Message,
        length: usize,
    }

    impl Builder<'_> {
        /// Start a new message: two header words (size, filled in by send()), then tags.
        fn start(words: &mut Message) -> Builder<'_> {
            words.0[1] = MAILBOX_REQUEST;
            Builder { words, length: 2 }
        }

        /// Add a tag with room for two values. Returns where its values are, so
        /// the caller can read the answers there after the call. (Every tag gets
        /// room for two values, even those that need one: more room is
        /// allowed, and simpler.)
        fn add_tag(&mut self, tag: u32, first: u32, second: u32) -> usize {
            let at = self.length;
            // tag, bytes of room for values, "request" (the answer sets bit 31), values
            self.words.0[at..at + 5].copy_from_slice(&[tag, 8, 0, first, second]);
            self.length += 5;
            at + 3
        }

        fn send(&mut self) -> Result<(), ()> {
            self.words.0[self.length] = TAG_END;
            self.length += 1;
            self.words.0[0] = (self.length * 4) as u32; // the size in bytes
            mailbox::call(self.words)
        }
    }

    pub fn find() -> Result<Framebuffer, Option<&'static str>> {
        MESSAGE.with(|message| {
            // Question 1: what mode did the firmware agree with the monitor?
            let mut builder = Builder::start(message);
            let mode = builder.add_tag(TAG_GET_PHYSICAL_SIZE, 0, 0);
            builder.send().map_err(|_| Some("the GPU's mailbox didn't work"))?;
            let (mut width, mut height) = (message.0[mode], message.0[mode + 1]);
            if width == 0 || height == 0 {
                width = DEFAULT_WIDTH; // no monitor yet: pick a safe mode (D3)
                height = DEFAULT_HEIGHT;
            }

            // Question 2: set it all up in one go, and tell us where the buffer is.
            let mut builder = Builder::start(message);
            let size = builder.add_tag(TAG_SET_PHYSICAL_SIZE, width, height);
            builder.add_tag(TAG_SET_VIRTUAL_SIZE, width, height);
            let depth = builder.add_tag(TAG_SET_DEPTH, BITS_PER_PIXEL, 0);
            let order = builder.add_tag(TAG_SET_PIXEL_ORDER, PIXEL_ORDER_RGB, 0);
            let buffer = builder.add_tag(TAG_ALLOCATE_BUFFER, BUFFER_ALIGNMENT, 0);
            let pitch = builder.add_tag(TAG_GET_PITCH, 0, 0);
            let sent = builder.send();
            let answer = &message.0;
            if sent.is_err() || answer[depth] != BITS_PER_PIXEL || answer[buffer] == 0 {
                return Err(Some("the GPU gave us no framebuffer"));
            }
            Ok(Framebuffer {
                pixels: (answer[buffer] & BUS_TO_ARM_MASK) as u64 as *mut u32,
                size: answer[buffer + 1] as u64,
                width: answer[size], // the firmware may have adjusted what we asked
                height: answer[size + 1],
                pixels_per_line: answer[pitch] / 4,
                red_in_low_byte: answer[order] == PIXEL_ORDER_RGB,
            })
        })
    }
}
