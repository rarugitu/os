//! screen.rs — drawing text on the framebuffer (PRD 0009 SCR-4 to SCR-11)
//!
//! The kernel prints to the screen exactly what it prints to the serial port
//! (kernel/console.rs calls `putc` for every character). On boards or boots
//! without a screen, every function here quietly does nothing.
//!
//! The screen is a grid of character cells, each 8x16 pixels (the font's size,
//! lib/font.rs). At 1024x768 that's 128 columns and 48 rows. We keep our own
//! copy of the grid: which character, in which colour, is in each cell.
//!
//! ```text
//! putc(b'A')                          the grid             the framebuffer
//! -> grid[row][column] = 'A'      +---+---+---+       one 32-bit word per pixel:
//! -> draw that one cell:          | H | e | n | ...   for each of the 16 rows of
//!    16 rows x 8 pixels           +---+---+---+       the glyph, 8 pixels: ink
//! -> move the cursor right        | > |   |   |       colour where the font has
//!                                 +---+---+---+       a 1 bit, black elsewhere
//! ```
//!
//! Scrolling: when a new line is needed below the last row, every row of the
//! grid moves up by one, the last row is cleared, and the whole screen is drawn
//! again from the grid. That only ever WRITES the framebuffer. Reading it back
//! would be slow: it isn't cached (cpu/mmu.rs, SCR-3).
//!
//! The cursor (SCR-7) is an underline in the bottom pixel row of its cell; that
//! row is empty in every glyph of the font, so it never hides a letter.
//!
//! On screens wider than 2,000 pixels, each font pixel becomes a 2x2 block, so
//! the text stays readable (D2).
//!
//! The mouse pointer (PRD 0010 HID-4) is a hand, pointing with its index
//! finger, drawn on top of the text. The fingertip is the "hot spot": the pixel
//! the pointer's position means, so the picture starts a little to the left of
//! and above it, and is clipped where it leaves the screen. To move it, we
//! redraw the grid cells it covered (from the grid, again never reading the
//! framebuffer), then draw it at its new place. Text drawn under it would cover
//! it, so `putc` draws it again at the end.
//!
//! Read next: kernel/console.rs, which sends every character here.

use super::framebuffer::{self, Framebuffer};
use crate::lib::font::{glyph, FONT_HEIGHT, FONT_WIDTH};
use crate::lib::global::Global;

const MAX_COLUMNS: usize = 240; // enough for 1920 pixels across
const MAX_ROWS: usize = 80; // enough for 1280 lines
const WIDE_SCREEN: u32 = 2000; // wider than this: draw the font twice as big
const CURSOR_ROW: u32 = FONT_HEIGHT - 1; // the glyph row where the cursor line goes

// Colours as 0xRRGGBB: red, green, blue, one byte each.
const RGB_BLACK: u32 = 0x00_0000;
const RGB_LIGHT_GREY: u32 = 0xc0_c0c0;
const RGB_CYAN: u32 = 0x5f_d7ff;
const RGB_YELLOW: u32 = 0xff_d75f;
const RGB_RED: u32 = 0xff_5f5f;
const RGB_WHITE: u32 = 0xff_ffff;
const RED_SHIFT: u32 = 16;
const BLUE_MASK: u32 = 0xff;
const GREEN_MASK: u32 = 0xff00;

/// The text colours (D4, SCR-11). Only the kernel switches them; programs
/// can't, and the serial output never changes.
#[derive(Clone, Copy, PartialEq)]
pub enum Colour {
    Normal,  // light grey: almost everything
    Banner,  // cyan: the "Heniek ..." line at boot
    Warning, // yellow: [user fault ...] reports
    Error,   // red: kernel crashes and panics
}

const POINTER_WIDTH: i32 = 16;
const POINTER_HEIGHT: i32 = 19;
const HOT_SPOT_X: i32 = 5; // the index fingertip, in the picture below
const HOT_SPOT_Y: i32 = 0;

/// The hand: X black edge, O white inside, . see-through.
const HAND: [&[u8; POINTER_WIDTH as usize]; POINTER_HEIGHT as usize] = [
    b".....XX.........", // the index finger, pointing up
    b"....XOOX........",
    b"....XOOX........",
    b"....XOOX........",
    b"....XOOX........",
    b"....XOOXXX......", // the middle finger,
    b"....XOOXOOXXX...", // the ring finger,
    b"....XOOXOOXOOXX.", // and the little finger, all curled
    b".XX.XOOXOOXOOXOX", // the thumb
    b"XOOXXOOOOOOOOXOX",
    b"XOOOXOOOOOOOOOOX",
    b".XOOXOOOOOOOOOOX",
    b"..XOOOOOOOOOOOOX",
    b"..XOOOOOOOOOOOX.",
    b"...XOOOOOOOOOOX.",
    b"...XOOOOOOOOOX..",
    b"....XOOOOOOOOX..",
    b"....XOOOOOOOOX..",
    b"....XXXXXXXXXX..", // the wrist
];

/// One cell of the grid: what's drawn there.
#[derive(Clone, Copy)]
struct Cell {
    character: u8,
    colour: Colour,
}

const BLANK: Cell = Cell { character: b' ', colour: Colour::Normal };
/// What the grid holds before `init`: all zero bytes, so the whole screen
/// static lives in .bss and costs nothing in the image (init fills in BLANK).
const UNUSED: Cell = Cell { character: 0, colour: Colour::Normal };

/// Everything the screen remembers.
struct Screen {
    ready: bool, // true once we have a screen
    fb: Framebuffer,
    grid: [[Cell; MAX_COLUMNS]; MAX_ROWS],
    columns: u32,  // the grid's size on this screen
    rows: u32,
    scale: u32,    // 1, or 2 on wide screens
    column: u32,   // the cursor. column == columns: the line is full
    row: u32,
    colour: Colour,
    ink: [u32; 4], // pixel values of the four colours, for this screen
    paper: u32,    // pixel value of the background
    pointer_shown: bool, // is the hand on the screen, and where its
    pointer_x: i32,      // picture's top left corner is (may be < 0)
    pointer_y: i32,
}

/// The screen. Big (the grid is about 38 KiB), so it is built in place, in
/// this static, never on the 16 KiB kernel stack.
static SCREEN: Global<Screen> = Global::new(Screen {
    ready: false,
    fb: Framebuffer {
        pixels: core::ptr::null_mut(),
        size: 0,
        width: 0,
        height: 0,
        pixels_per_line: 0,
        red_in_low_byte: false,
    },
    grid: [[UNUSED; MAX_COLUMNS]; MAX_ROWS],
    columns: 0,
    rows: 0,
    scale: 0,
    column: 0,
    row: 0,
    colour: Colour::Normal,
    ink: [0; 4],
    paper: 0,
    pointer_shown: false,
    pointer_x: 0,
    pointer_y: 0,
});
/// Why there's no screen, if there isn't (None: nothing to say).
static PROBLEM: Global<Option<&'static str>> = Global::new(None);
/// The current colour, kept even without a screen.
static COLOUR: Global<Colour> = Global::new(Colour::Normal);
/// True while drawing. It stops a crash inside the drawing code from trying to
/// draw its own crash report, which would crash again (and would borrow SCREEN
/// twice). The serial port still gets the report.
static BUSY: Global<bool> = Global::new(false);

/// Run `draw` with the screen, unless there is none or it is busy already.
fn with_screen(draw: impl FnOnce(&mut Screen)) {
    if BUSY.get() {
        return;
    }
    BUSY.set(true);
    SCREEN.with(|screen| {
        if screen.ready {
            screen.colour = COLOUR.get();
            draw(screen);
        }
    });
    BUSY.set(false);
}

impl Screen {
    /// Turn 0xRRGGBB into this framebuffer's pixel format.
    fn pixel_value(&self, rgb: u32) -> u32 {
        if !self.fb.red_in_low_byte {
            return rgb; // BGRX: the 32-bit value is already 0x00RRGGBB
        }
        (rgb >> RED_SHIFT) | (rgb & GREEN_MASK) | ((rgb & BLUE_MASK) << RED_SHIFT)
    }

    /// Write one pixel, `index` words from the top-left one.
    fn write_pixel(&self, index: u64, value: u32) {
        // SAFETY: every caller keeps index inside the visible screen, which
        // lies inside the framebuffer the firmware gave us.
        unsafe { core::ptr::write_volatile(self.fb.pixels.add(index as usize), value) };
    }

    /// Draw the cell at (x, y) of the grid from the grid, with or without the cursor.
    fn draw_cell(&self, x: u32, y: u32, with_cursor: bool) {
        let cell = self.grid[y as usize][x as usize];
        let rows = glyph(cell.character);
        let foreground = self.ink[cell.colour as usize];
        let line_length = self.fb.pixels_per_line as u64;
        let top_left = y as u64 * (FONT_HEIGHT * self.scale) as u64 * line_length
            + (x * FONT_WIDTH * self.scale) as u64;
        for line in 0..FONT_HEIGHT * self.scale {
            // One byte per row; bit 7 is the left pixel.
            let mut bits = rows[(line / self.scale) as usize];
            if with_cursor && line / self.scale == CURSOR_ROW {
                bits = 0xff;
            }
            let start = top_left + line as u64 * line_length;
            for i in 0..FONT_WIDTH * self.scale {
                let ink = bits & (0x80 >> (i / self.scale)) != 0;
                self.write_pixel(start + i as u64, if ink { foreground } else { self.paper });
            }
        }
    }

    /// Draw or erase the cursor. When the line is full there's no cell to put it in.
    fn draw_cursor(&self, visible: bool) {
        if self.column < self.columns {
            self.draw_cell(self.column, self.row, visible);
        }
    }

    /// The pixel index of screen pixel (x, y), if it is on the screen.
    fn pixel_at(&self, x: i32, y: i32) -> Option<u64> {
        if x < 0 || y < 0 || x as u32 >= self.fb.width || y as u32 >= self.fb.height {
            return None;
        }
        Some(y as u64 * self.fb.pixels_per_line as u64 + x as u64)
    }

    /// Draw the hand at (pointer_x, pointer_y), clipped at the screen's edges.
    fn draw_pointer(&self) {
        let white = self.pixel_value(RGB_WHITE);
        let scale = self.scale as i32;
        for line in 0..POINTER_HEIGHT * scale {
            for i in 0..POINTER_WIDTH * scale {
                let dot = HAND[(line / scale) as usize][(i / scale) as usize];
                if let (true, Some(pixel)) =
                    (dot != b'.', self.pixel_at(self.pointer_x + i, self.pointer_y + line))
                {
                    self.write_pixel(pixel, if dot == b'X' { self.paper } else { white });
                }
            }
        }
    }

    /// Take the hand away: redraw every grid cell it touched, and paint the
    /// margins (outside the grid, right and bottom) black again.
    fn erase_pointer(&self) {
        let scale = self.scale as i32;
        let (cell_width, cell_height) = (FONT_WIDTH as i32 * scale, FONT_HEIGHT as i32 * scale);
        let (left, top) = (self.pointer_x.max(0), self.pointer_y.max(0));
        let right = self.pointer_x + POINTER_WIDTH * scale; // one past the last pixel
        let bottom = self.pointer_y + POINTER_HEIGHT * scale;
        let (grid_width, grid_height) =
            (self.columns as i32 * cell_width, self.rows as i32 * cell_height);
        for y in top..bottom {
            for x in left..right {
                if let Some(pixel) = self.pixel_at(x, y) {
                    if x >= grid_width || y >= grid_height {
                        self.write_pixel(pixel, self.paper);
                    }
                }
            }
        }
        for y in (top / cell_height)..=((bottom - 1) / cell_height).min(self.rows as i32 - 1) {
            for x in (left / cell_width)..=((right - 1) / cell_width).min(self.columns as i32 - 1) {
                let (x, y) = (x as u32, y as u32);
                self.draw_cell(x, y, x == self.column && y == self.row);
            }
        }
    }

    fn clear_row(&mut self, y: u32) {
        self.grid[y as usize] = [BLANK; MAX_COLUMNS];
    }

    /// Move every row up by one, clear the last, and draw everything again.
    fn scroll(&mut self) {
        self.grid.copy_within(1..self.rows as usize, 0);
        self.clear_row(self.rows - 1);
        for y in 0..self.rows {
            for x in 0..self.columns {
                self.draw_cell(x, y, false);
            }
        }
    }

    fn new_line(&mut self) {
        self.column = 0;
        if self.row + 1 < self.rows {
            self.row += 1;
        } else {
            self.scroll();
        }
    }

    fn putc(&mut self, byte: u8) {
        self.draw_cursor(false);
        match byte {
            b'\n' => self.new_line(),
            b'\r' => self.column = 0,
            b'\x08' => {
                // backspace
                if self.column > 0 {
                    self.column -= 1;
                } else if self.row > 0 {
                    self.row -= 1; // the input line had wrapped: back to the end of the one above
                    self.column = self.columns - 1;
                }
            }
            _ => {
                if self.column == self.columns {
                    self.new_line(); // wrap at the right edge
                }
                self.grid[self.row as usize][self.column as usize] =
                    Cell { character: byte, colour: self.colour };
                self.draw_cell(self.column, self.row, false);
                self.column += 1;
            }
        }
        self.draw_cursor(true);
        if self.pointer_shown {
            self.draw_pointer(); // the text may have been drawn over it
        }
    }
}

/// Find the framebuffer and clear it. Call early, before the MMU is on.
pub fn init() {
    let fb = match framebuffer::find() {
        Ok(fb) => fb,
        Err(problem) => {
            PROBLEM.set(problem);
            return;
        }
    };
    SCREEN.with(|screen| {
        let scale = if fb.width > WIDE_SCREEN { 2 } else { 1 };
        screen.fb = fb;
        screen.scale = scale;
        screen.columns = (fb.width / (FONT_WIDTH * scale)).min(MAX_COLUMNS as u32);
        screen.rows = (fb.height / (FONT_HEIGHT * scale)).min(MAX_ROWS as u32);
        screen.paper = screen.pixel_value(RGB_BLACK);
        let colours = [RGB_LIGHT_GREY, RGB_CYAN, RGB_YELLOW, RGB_RED]; // in Colour's order
        screen.ink = colours.map(|rgb| screen.pixel_value(rgb));

        // Paint every pixel black, margins included: whatever the firmware or
        // the EFI loader left on the screen disappears (PAR-6).
        for y in 0..fb.height as u64 {
            for x in 0..fb.width as u64 {
                screen.write_pixel(y * fb.pixels_per_line as u64 + x, screen.paper);
            }
        }
        for y in 0..screen.rows {
            screen.clear_row(y);
        }
        screen.ready = true;
        screen.draw_cursor(true);
    });
}

/// Print one line saying what screen we got, or why there is none.
pub fn print_status() {
    if let Some(size) = size() {
        kprint!("Screen: {}x{} pixels, {}x{} characters.\n",
                size.width, size.height, size.columns, size.rows);
    } else if let Some(problem) = PROBLEM.get() {
        kprint!("Screen: none ({}).\n", problem);
    }
}

/// Draw one character at the cursor: printable ASCII, '\n', '\r' or '\x08'.
pub fn putc(byte: u8) {
    with_screen(|screen| screen.putc(byte));
}

/// Draw from now on in this colour.
pub fn set_colour(colour: Colour) {
    COLOUR.set(colour);
}

/// Where the framebuffer is and how big, for the page tables: None if there's no screen.
pub fn memory() -> Option<(u64, u64)> {
    SCREEN.with(|screen| screen.ready.then(|| (screen.fb.pixels as u64, screen.fb.size)))
}

/// The screen's size in pixels and in characters.
#[derive(Clone, Copy)]
pub struct Size {
    pub width: u32,
    pub height: u32,
    pub columns: u32,
    pub rows: u32,
}

/// None if there's no screen.
pub fn size() -> Option<Size> {
    SCREEN.with(|screen| {
        screen.ready.then(|| Size {
            width: screen.fb.width,
            height: screen.fb.height,
            columns: screen.columns,
            rows: screen.rows,
        })
    })
}

/// Show the mouse pointer, a pointing hand, with its fingertip at pixel (x, y),
/// or hide it (PRD 0010 HID-4).
pub fn pointer(x: i32, y: i32, visible: bool) {
    with_screen(|screen| {
        if screen.pointer_shown {
            screen.erase_pointer();
        }
        let scale = screen.scale as i32;
        screen.pointer_x = x - HOT_SPOT_X * scale; // so the fingertip is at (x, y)
        screen.pointer_y = y - HOT_SPOT_Y * scale;
        screen.pointer_shown = visible;
        if visible {
            screen.draw_pointer();
        }
    });
}
