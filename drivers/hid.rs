//! hid.rs — from USB reports to keys and pointer moves (PRD 0010 HID-1 to HID-7)
//!
//! USB keyboards and pointing devices are "HID" devices (Human Interface
//! Device). drivers/usb.rs sets them up and passes their reports here; we turn
//! them into characters for the console and a pointer position for the screen
//! and the `mouse` command.
//!
//! A keyboard in "boot protocol" sends an 8-byte report whenever a key goes
//! down or up. It lists what's held right now, not what changed:
//!
//! ```text
//! byte 0     modifiers: bit 0/4 Ctrl, bit 1/5 Shift (left/right), ...
//! byte 1     reserved
//! bytes 2-7  up to six keys held, as "usage" numbers: 0x04 = A, 0x05 = B,
//!            ..., 0x28 = Enter. Not ASCII: a key's position, not its letter.
//! ```
//!
//! So a key was just pressed if it's in this report but wasn't in the last one.
//! We turn it into the bytes a serial terminal would send (US layout, D2):
//! letters, digits, symbols, Enter as '\r', Backspace as 0x7f, arrows as the
//! escape sequences ESC [ A to D. Held keys repeat after half a second (HID-2).
//!
//! A mouse's boot report is 3 bytes: buttons, then how far it moved in X and Y
//! (signed). A tablet (QEMU's pointer) says where the pointer IS instead, as X
//! and Y from 0 to some maximum. Pointers without the boot protocol come with
//! a "report descriptor", a little program in bytes that describes each field
//! of their reports: we look for X, Y and the buttons, and whether X and Y are
//! absolute (where it is) or relative (how far it moved). Parallels' pointer
//! has one interface of each kind and uses either, so we listen to both.
//!
//! Read next: drivers/screen.rs (the pointer is drawn there), kernel/console.rs.
//! Reference: USB HID 1.11 (appendix B: boot protocol; section 6.2.2: report
//!            descriptors) and the HID Usage Tables (chapter 10: keyboard).

use crate::cpu::read_sysreg;
use crate::drivers::screen;
use crate::drivers::timer::ms_from_now;
use crate::lib::global::Global;

/// What a USB interface is, for us. (The numbers are what USB_DEBUG prints.)
#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Keyboard = 1, // boot protocol: 8-byte reports of keys held down
    Mouse = 2,    // boot protocol: buttons and relative movement
    Pointer = 3,  // X, Y and buttons found in its report descriptor (HID-7)
    Hub = 0x10,   // not HID: a hub's "ports changed" endpoint (drivers/usb.rs)
}

/// Where a pointer's field is in its reports, from its report descriptor.
#[derive(Clone, Copy)]
pub struct Field {
    pub offset: u32,  // in bits
    pub size: u32,    // in bits; 0: not found
    pub maximum: u32, // the largest value, for absolute X and Y
}

/// Where all of a pointer's fields are.
#[derive(Clone, Copy)]
pub struct Layout {
    pub report_id: u32, // the first byte of its reports, or 0 if they have none
    pub relative: bool, // X and Y say how far it moved, not where it is
    pub x: Field,
    pub y: Field,
    pub buttons: [Field; 3],
}

const NO_FIELD: Field = Field { offset: 0, size: 0, maximum: 0 };
impl Layout {
    pub const NONE: Layout =
        Layout { report_id: 0, relative: false, x: NO_FIELD, y: NO_FIELD, buttons: [NO_FIELD; 3] };
}

/// The pointer: is there a mouse or tablet, where is it, which buttons are
/// down (bit 0 left, 1 right, 2 middle, as USB numbers them).
#[derive(Clone, Copy)]
pub struct Pointer {
    pub present: bool,
    pub x: i32,
    pub y: i32,
    pub buttons: u32,
}

// ---- Keyboard ----------------------------------------------------------
const USAGE_A: u8 = 0x04;
const USAGE_LAST_PLAIN: u8 = 0x38; // '/': the last key in the tables below
const USAGE_CAPS_LOCK: u8 = 0x39;
const USAGE_RIGHT: u8 = 0x4f; // then left, down, up
const USAGE_UP: u8 = 0x52;
const LETTERS: u8 = 26;
const MODIFIER_CTRL: u8 = 0x11; // left or right
const MODIFIER_SHIFT: u8 = 0x22;
const KEYS_IN_REPORT: usize = 6;
const CTRL_MASK: u8 = 0x1f; // Ctrl+A = 1, ..., Ctrl+Z = 26
const ESCAPE: u8 = 0x1b;
const REPEAT_DELAY_MS: u64 = 500; // HID-2
const REPEAT_EVERY_MS: u64 = 33; // about 30 a second
const QUEUE_SIZE: usize = 32;

/// What each key from A (0x04) to / (0x38) types, without and with Shift.
const PLAIN: &[u8] = b"abcdefghijklmnopqrstuvwxyz1234567890\r\x1b\x7f\t -=[]\\#;'`,./";
const SHIFTED: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ!@#$%^&*()\r\x1b\x7f\t _+{}|~:\"~<>?";
const ARROWS: &[u8] = b"CDBA"; // right, left, down, up: ESC [ C ...

struct Keyboard {
    queue: [u8; QUEUE_SIZE], // typed characters waiting for the console
    head: u32,
    tail: u32,
    held: [u8; KEYS_IN_REPORT],
    modifiers: u8,
    caps_lock: bool,
    repeat_key: u8,
    repeat_at: u64,
}

static KEYBOARD: Global<Keyboard> = Global::new(Keyboard {
    queue: [0; QUEUE_SIZE],
    head: 0,
    tail: 0,
    held: [0; KEYS_IN_REPORT],
    modifiers: 0,
    caps_lock: false,
    repeat_key: 0,
    repeat_at: 0,
});

// ---- Pointer -----------------------------------------------------------
const DEFAULT_WIDTH: i32 = 1024; // the pointer's range when there's no screen
const DEFAULT_HEIGHT: i32 = 768;
const BUTTONS_MASK: u32 = 0x7;

static POINTER: Global<Pointer> = Global::new(Pointer { present: false, x: 0, y: 0, buttons: 0 });
static POINTERS: Global<u32> = Global::new(0); // mice and tablets attached

impl Keyboard {
    fn push(&mut self, c: u8) {
        if (self.tail.wrapping_sub(self.head) as usize) < QUEUE_SIZE {
            self.queue[self.tail as usize % QUEUE_SIZE] = c;
            self.tail = self.tail.wrapping_add(1);
        }
    }

    fn is_empty(&self) -> bool {
        self.head == self.tail
    }

    /// One key went down: queue what it types.
    fn press(&mut self, usage: u8) {
        if usage == USAGE_CAPS_LOCK {
            self.caps_lock = !self.caps_lock;
        } else if (USAGE_RIGHT..=USAGE_UP).contains(&usage) {
            self.push(ESCAPE);
            self.push(b'[');
            self.push(ARROWS[(usage - USAGE_RIGHT) as usize]);
        } else if (USAGE_A..=USAGE_LAST_PLAIN).contains(&usage) {
            let mut shift = self.modifiers & MODIFIER_SHIFT != 0;
            if self.caps_lock && usage < USAGE_A + LETTERS {
                shift = !shift; // Caps Lock only affects letters
            }
            let mut c = (if shift { SHIFTED } else { PLAIN })[(usage - USAGE_A) as usize];
            if self.modifiers & MODIFIER_CTRL != 0 && c.is_ascii_lowercase() {
                c &= CTRL_MASK; // Ctrl+C = 3, the "interrupt" the shell knows
            }
            self.push(c);
        }
    }

    fn report(&mut self, report: &[u8]) {
        if report.len() < 2 + KEYS_IN_REPORT {
            return;
        }
        self.modifiers = report[0];
        let keys = &report[2..2 + KEYS_IN_REPORT];
        let mut repeat_still_held = false;
        for &key in keys.iter().filter(|&&key| key != 0) {
            if !self.held.contains(&key) {
                self.press(key);
                self.repeat_key = key;
                self.repeat_at = ms_from_now(REPEAT_DELAY_MS);
                repeat_still_held = true;
            }
            repeat_still_held |= key == self.repeat_key;
        }
        if !repeat_still_held {
            self.repeat_key = 0; // released: stop repeating
        }
        self.held.copy_from_slice(keys);
    }
}

/// The next character typed on a USB keyboard, if there is one.
pub fn getc() -> Option<u8> {
    KEYBOARD.with(|k| {
        if k.repeat_key != 0 && k.is_empty() && read_sysreg!(cntpct_el0) > k.repeat_at {
            k.press(k.repeat_key);
            k.repeat_at = ms_from_now(REPEAT_EVERY_MS);
        }
        if k.is_empty() {
            return None;
        }
        let c = k.queue[k.head as usize % QUEUE_SIZE];
        k.head = k.head.wrapping_add(1);
        Some(c)
    })
}

pub fn key_waiting() -> bool {
    KEYBOARD.with(|k| !k.is_empty())
}

// ---- Pointer -----------------------------------------------------------

/// The pointer's range: the screen, or a made-up one without a screen.
fn pointer_area() -> (i32, i32) {
    screen::size().map_or((DEFAULT_WIDTH, DEFAULT_HEIGHT), |s| (s.width as i32, s.height as i32))
}

fn move_pointer(x: i32, y: i32, buttons: u32) {
    let (width, height) = pointer_area();
    let pointer = POINTER.with(|p| {
        p.x = x.min(width - 1).max(0);
        p.y = y.min(height - 1).max(0);
        p.buttons = buttons & BUTTONS_MASK;
        *p
    });
    screen::pointer(pointer.x, pointer.y, true);
}

/// Read `size` bits starting at bit `offset` of a report (little-endian).
fn bits(report: &[u8], offset: u32, size: u32) -> u32 {
    let bit_set = |at: u32| report.get(at as usize / 8).is_some_and(|byte| byte >> (at % 8) & 1 != 0);
    (0..size.min(32)).filter(|&bit| bit_set(offset + bit)).fold(0, |value, bit| value | 1 << bit)
}

/// A field's value as a signed number: its top bit is the sign.
fn signed_bits(report: &[u8], field: &Field) -> i32 {
    let mut value = bits(report, field.offset, field.size);
    if field.size > 0 && field.size < 32 && (value >> (field.size - 1)) & 1 != 0 {
        value |= !0 << field.size; // negative: fill the bits above with ones
    }
    value as i32
}

/// A report from a pointer described by a report descriptor (HID-7).
fn pointer_report(layout: &Layout, report: &[u8]) {
    if layout.report_id != 0 && report.first().map(|&id| id as u32) != Some(layout.report_id) {
        return; // some other report this interface sends
    }
    let mut buttons = 0;
    for (i, button) in layout.buttons.iter().enumerate() {
        if button.size != 0 && bits(report, button.offset, 1) != 0 {
            buttons |= 1 << i;
        }
    }
    if layout.relative {
        let p = POINTER.get();
        move_pointer(p.x.saturating_add(signed_bits(report, &layout.x)),
                     p.y.saturating_add(signed_bits(report, &layout.y)), buttons);
        return;
    }
    // Scale 0..maximum to 0..width-1 (64-bit maths: no overflow).
    let (width, height) = pointer_area();
    let scale = |field: &Field, range: i32| {
        (bits(report, field.offset, field.size) as u64 * range as u64 / (field.maximum as u64 + 1)) as i32
    };
    move_pointer(scale(&layout.x, width), scale(&layout.y, height), buttons);
}

/// A report arrived from an interface of this kind (for a Pointer, with this layout).
pub fn report(kind: Kind, layout: &Layout, report: &[u8]) {
    match kind {
        Kind::Keyboard => KEYBOARD.with(|k| k.report(report)),
        Kind::Mouse if report.len() >= 3 => {
            let p = POINTER.get();
            move_pointer(p.x + report[1] as i8 as i32, p.y + report[2] as i8 as i32, report[0] as u32);
        }
        Kind::Pointer => pointer_report(layout, report),
        _ => {}
    }
}

/// A device of this kind appeared.
pub fn attach(kind: Kind) {
    if kind == Kind::Keyboard {
        return; // nothing to set up: its characters just go into the queue
    }
    POINTERS.set(POINTERS.get() + 1);
    if POINTERS.get() == 1 {
        let (width, height) = pointer_area();
        POINTER.with(|p| p.present = true);
        move_pointer(width / 2, height / 2, 0); // start in the middle (HID-3)
    }
}

/// A device of this kind went away.
pub fn detach(kind: Kind) {
    if kind == Kind::Keyboard {
        KEYBOARD.with(|k| {
            k.repeat_key = 0;
            k.held = [0; KEYS_IN_REPORT];
        });
        return;
    }
    POINTERS.set(POINTERS.get().saturating_sub(1));
    if POINTERS.get() == 0 {
        POINTER.with(|p| p.present = false);
        screen::pointer(0, 0, false);
    }
}

/// The pointer: where it is, and its buttons.
pub fn pointer() -> Pointer {
    POINTER.get()
}

// ---- Report descriptors (HID-7) -------------------------------------------
// A report descriptor is a list of "items": one prefix byte (tag, type, and
// how many data bytes follow: 0, 1, 2 or 4), then the data. Three types:
//   global  settings that stay until changed: usage page, logical maximum,
//           report size (bits per field), report count, report ID
//   local   settings for the next main item only: usages ("X", "Y", "button 1")
//   main    "Input": that many fields of that size are in the report, here
// An interface can send several kinds of report, each starting with its own
// report ID byte, so we keep the bit position for each ID separately. We note
// where X, Y and buttons 1-3 land, and use the first report that has X and Y.
// Everything else is counted (for the bit positions) and skipped.
const ITEM_MAIN: u8 = 0;
const ITEM_GLOBAL: u8 = 1;
const ITEM_LOCAL: u8 = 2;
const MAIN_INPUT: u8 = 8;
const GLOBAL_PAGE: u8 = 0;
const GLOBAL_MAXIMUM: u8 = 2;
const GLOBAL_SIZE: u8 = 7;
const GLOBAL_REPORT_ID: u8 = 8;
const GLOBAL_COUNT: u8 = 9;
const LOCAL_USAGE: u8 = 0;
const LOCAL_USAGE_MIN: u8 = 1;
const INPUT_CONSTANT: u32 = 1; // padding, not data
const INPUT_RELATIVE: u32 = 4; // how far it moved, not where it is
const LONG_ITEM: u8 = 0xfe; // a rare item form, skipped whole
const PAGE_DESKTOP: u32 = 1;
const PAGE_BUTTON: u32 = 9;
const USAGE_X: u32 = 0x30;
const USAGE_Y: u32 = 0x31;
const MAX_USAGES: usize = 8;
const USAGE_MASK: u32 = 0xffff; // a 4-byte usage holds its page in the top half
const REPORT_ID_BITS: u32 = 8;
const MAX_REPORTS: usize = 4; // report IDs we keep track of per interface

/// One kind of report: its ID, how many bits we've counted, what's where.
#[derive(Clone, Copy)]
struct Report {
    id: u32,
    bit: u32,
    layout: Layout,
}

impl Report {
    /// The field at the report's current bit has this page and usage: one we want?
    fn note_field(&mut self, page: u32, usage: u32, size: u32, maximum: u32, relative: bool) {
        let field = Field { offset: self.bit, size, maximum };
        let layout = &mut self.layout;
        if page == PAGE_DESKTOP && usage == USAGE_X && layout.x.size == 0 {
            layout.x = field;
            layout.relative = relative;
        } else if page == PAGE_DESKTOP && usage == USAGE_Y && layout.y.size == 0 {
            layout.y = field;
        } else if page == PAGE_BUTTON && (1..=3).contains(&usage)
            && layout.buttons[usage as usize - 1].size == 0 {
            layout.buttons[usage as usize - 1] = field;
        }
    }
}

/// The report with this ID: found, or started (its fields begin after the ID
/// byte). None if there's no room for another one.
fn find_report(reports: &mut [Report; MAX_REPORTS], count: &mut usize, id: u32) -> Option<usize> {
    if let Some(i) = reports[..*count].iter().position(|r| r.id == id) {
        return Some(i);
    }
    if *count == MAX_REPORTS {
        return None;
    }
    let bit = if id != 0 { REPORT_ID_BITS } else { 0 };
    reports[*count] = Report { id, bit, layout: Layout { report_id: id, ..Layout::NONE } };
    *count += 1;
    Some(*count - 1)
}

/// Read a pointer's report descriptor: where X, Y and its buttons are, or
/// None if it has no X and Y.
pub fn parse_pointer(d: &[u8]) -> Option<Layout> {
    let (mut page, mut maximum, mut size, mut count, mut usage_min) = (0, 0, 0, 0, 0u32);
    let mut usages = [0u32; MAX_USAGES];
    let mut usage_count = 0;
    let mut reports = [Report { id: 0, bit: 0, layout: Layout::NONE }; MAX_REPORTS];
    let mut report_count = 0;
    let mut current = find_report(&mut reports, &mut report_count, 0);

    let mut i = 0;
    while i < d.len() {
        let Some(r) = current else { break }; // too many report IDs: stop here
        let prefix = d[i];
        if prefix == LONG_ITEM {
            i += 3 + d.get(i + 1).map_or(0, |&n| n as usize);
            continue;
        }
        let data_bytes = if prefix & 3 == 3 { 4 } else { (prefix & 3) as usize };
        let Some(data) = d.get(i + 1..i + 1 + data_bytes) else { break };
        let value = data.iter().rev().fold(0u32, |value, &byte| value << 8 | byte as u32);
        let (kind, tag) = ((prefix >> 2) & 3, prefix >> 4);
        i += 1 + data_bytes;

        match (kind, tag) {
            (ITEM_GLOBAL, GLOBAL_PAGE) => page = value,
            (ITEM_GLOBAL, GLOBAL_MAXIMUM) => maximum = value,
            (ITEM_GLOBAL, GLOBAL_SIZE) => size = value,
            (ITEM_GLOBAL, GLOBAL_COUNT) => count = value,
            (ITEM_GLOBAL, GLOBAL_REPORT_ID) => {
                current = find_report(&mut reports, &mut report_count, value);
            }
            (ITEM_LOCAL, LOCAL_USAGE) if usage_count < MAX_USAGES => {
                usages[usage_count] = value & USAGE_MASK;
                usage_count += 1;
            }
            (ITEM_LOCAL, LOCAL_USAGE_MIN) => usage_min = value,
            (ITEM_MAIN, _) => {
                if tag == MAIN_INPUT {
                    for k in 0..count {
                        // Usages are listed one per field, the last one
                        // repeating, or given as a range starting at usage_min.
                        let usage = match usage_count {
                            0 => usage_min.wrapping_add(k),
                            n => usages[(k as usize).min(n - 1)],
                        };
                        if value & INPUT_CONSTANT == 0 {
                            reports[r].note_field(page, usage, size, maximum, value & INPUT_RELATIVE != 0);
                        }
                        reports[r].bit = reports[r].bit.wrapping_add(size);
                    }
                }
                usage_count = 0; // local settings end with each main item
                usage_min = 0;
            }
            _ => {}
        }
    }
    let found = reports[..report_count].iter().find(|r| r.layout.x.size != 0 && r.layout.y.size != 0)?;
    let mut layout = found.layout;
    layout.x.maximum = layout.x.maximum.max(1);
    layout.y.maximum = layout.y.maximum.max(1);
    #[cfg(usb_debug)]
    kprint!("usbdbg: pointer: report ID {}, {}, X at bit {} ({} bits, max {}), Y at bit {} ({} bits), \
             buttons at bits {} {} {}\n",
            layout.report_id, if layout.relative { "relative" } else { "absolute" }, layout.x.offset,
            layout.x.size, layout.x.maximum, layout.y.offset, layout.y.size, layout.buttons[0].offset,
            layout.buttons[1].offset, layout.buttons[2].offset);
    Some(layout)
}
