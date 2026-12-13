/*
 * screen.c — drawing text on the framebuffer (PRD 0009 SCR-4 to SCR-11)
 *
 * The screen is a grid of character cells, each 8x16 pixels (the font's
 * size, lib/font.c). At 1024x768 that's 128 columns and 48 rows. We keep our
 * own copy of the grid: which character, in which colour, is in each cell.
 *
 *   screen_putc('A')                    the grid             the framebuffer
 *   -> grid[row][column] = 'A'      +---+---+---+       one 32-bit word per pixel:
 *   -> draw that one cell:          | H | e | n | ...   for each of the 16 rows of
 *      16 rows x 8 pixels           +---+---+---+       the glyph, 8 pixels: ink
 *   -> move the cursor right        | > |   |   |       colour where the font has
 *                                   +---+---+---+       a 1 bit, black elsewhere
 *
 * Scrolling: when a new line is needed below the last row, every row of
 * the grid moves up by one, the last row is cleared, and the whole screen is
 * drawn again from the grid. That only ever WRITES the framebuffer. Reading
 * it back would be slow: it isn't cached (cpu/mmu.c, SCR-3).
 *
 * The cursor (SCR-7) is an underline in the bottom pixel row of its cell;
 * that row is empty in every glyph of the font, so it never hides a letter.
 *
 * On screens wider than 2,000 pixels, each font pixel becomes a 2x2 block,
 * so the text stays readable (D2).
 *
 * Read next: kernel/console.c, which sends every character here.
 */
#include <stdint.h>

#include "drivers/screen.h"
#include "drivers/framebuffer.h"
#include "kernel/kernel.h"
#include "lib/font.h"
#include "lib/string.h"

#define MAX_COLUMNS 240               /* enough for 1920 pixels across */
#define MAX_ROWS    80                /* enough for 1280 lines */
#define WIDE_SCREEN 2000              /* wider than this: draw the font twice as big */
#define CURSOR_ROW  (FONT_HEIGHT - 1) /* the glyph row where the cursor line goes */

/* Colours as 0xRRGGBB: red, green, blue, one byte each. */
#define RGB_BLACK      0x000000
#define RGB_LIGHT_GREY 0xc0c0c0
#define RGB_CYAN       0x5fd7ff
#define RGB_YELLOW     0xffd75f
#define RGB_RED        0xff5f5f
#define RED_SHIFT      16
#define BLUE_MASK      0xff
#define GREEN_MASK     0xff00

/* One cell of the grid: what's drawn there. */
struct cell {
    char character;
    uint8_t colour; /* an enum screen_colour */
};

static struct framebuffer fb;
static struct cell grid[MAX_ROWS][MAX_COLUMNS];
static uint32_t columns, rows; /* the grid's size on this screen */
static uint32_t scale;         /* 1, or 2 on wide screens */
static uint32_t column, row;   /* the cursor. column == columns: the line is full */
static uint8_t colour = COLOUR_NORMAL;
static uint32_t ink[4];     /* pixel values of the four colours, for this screen */
static uint32_t paper;      /* pixel value of the background */
static const char *problem; /* why there's no screen, if there isn't */
static int ready;           /* 1 once we have a screen */
static int busy;            /* 1 while drawing (see screen_putc) */

/* Turn 0xRRGGBB into this framebuffer's pixel format. */
static uint32_t pixel_value(uint32_t rgb)
{
    if (!fb.red_in_low_byte) {
        return rgb; /* BGRX: the 32-bit value is already 0x00RRGGBB */
    }
    return (rgb >> RED_SHIFT) | (rgb & GREEN_MASK) | ((rgb & BLUE_MASK) << RED_SHIFT);
}

/* Draw the cell at (x, y) of the grid from the grid, with or without the cursor. */
static void draw_cell(uint32_t x, uint32_t y, int with_cursor)
{
    const struct cell *cell = &grid[y][x];
    const uint8_t *glyph = font_glyph(cell->character);
    uint32_t foreground = ink[cell->colour];
    uint32_t *top_left =
        fb.pixels + (uint64_t)y * FONT_HEIGHT * scale * fb.pixels_per_line + x * FONT_WIDTH * scale;

    for (uint32_t line = 0; line < FONT_HEIGHT * scale; line++) {
        uint8_t bits = glyph[line / scale]; /* one byte per row; bit 7 is the left pixel */
        if (with_cursor && line / scale == CURSOR_ROW) {
            bits = 0xff;
        }
        uint32_t *pixel = top_left + (uint64_t)line * fb.pixels_per_line;
        for (uint32_t i = 0; i < FONT_WIDTH * scale; i++) {
            pixel[i] = (bits & (0x80 >> (i / scale))) ? foreground : paper;
        }
    }
}

/* Draw or erase the cursor. When the line is full there's no cell to put it in. */
static void draw_cursor(int visible)
{
    if (column < columns) {
        draw_cell(column, row, visible);
    }
}

static void clear_row(uint32_t y)
{
    for (uint32_t x = 0; x < columns; x++) {
        grid[y][x] = (struct cell){' ', COLOUR_NORMAL};
    }
}

/* Move every row up by one, clear the last, and draw everything again. */
static void scroll(void)
{
    for (uint32_t y = 0; y + 1 < rows; y++) {
        memcpy(grid[y], grid[y + 1], columns * sizeof(struct cell));
    }
    clear_row(rows - 1);
    for (uint32_t y = 0; y < rows; y++) {
        for (uint32_t x = 0; x < columns; x++) {
            draw_cell(x, y, 0);
        }
    }
}

static void new_line(void)
{
    column = 0;
    if (row + 1 < rows) {
        row++;
    } else {
        scroll();
    }
}

void screen_init(void)
{
    if (framebuffer_init(&fb, &problem) != 0) {
        return;
    }
    scale = fb.width > WIDE_SCREEN ? 2 : 1;
    columns = fb.width / (FONT_WIDTH * scale);
    rows = fb.height / (FONT_HEIGHT * scale);
    columns = columns > MAX_COLUMNS ? MAX_COLUMNS : columns;
    rows = rows > MAX_ROWS ? MAX_ROWS : rows;

    paper = pixel_value(RGB_BLACK);
    ink[COLOUR_NORMAL] = pixel_value(RGB_LIGHT_GREY);
    ink[COLOUR_BANNER] = pixel_value(RGB_CYAN);
    ink[COLOUR_WARNING] = pixel_value(RGB_YELLOW);
    ink[COLOUR_ERROR] = pixel_value(RGB_RED);

    /* Paint every pixel black, margins included: whatever the firmware or
     * the EFI loader left on the screen disappears (PAR-6). */
    for (uint32_t y = 0; y < fb.height; y++) {
        uint32_t *line = fb.pixels + (uint64_t)y * fb.pixels_per_line;
        for (uint32_t x = 0; x < fb.width; x++) {
            line[x] = paper;
        }
    }
    for (uint32_t y = 0; y < rows; y++) {
        clear_row(y);
    }
    ready = 1;
    draw_cursor(1);
}

void screen_print_status(void)
{
    if (ready) {
        kprintf("Screen: %ux%u pixels, %ux%u characters.\n", fb.width, fb.height, columns, rows);
    } else if (problem) {
        kprintf("Screen: none (%s).\n", problem);
    }
}

void screen_putc(char c)
{
    /* "busy" stops a crash inside the drawing code from trying to draw its
     * own crash report, which would crash again. The serial port still gets it. */
    if (!ready || busy) {
        return;
    }
    busy = 1;
    draw_cursor(0);
    switch (c) {
    case '\n':
        new_line();
        break;
    case '\r':
        column = 0;
        break;
    case '\b':
        if (column > 0) {
            column--;
        } else if (row > 0) {
            row--; /* the input line had wrapped: back to the end of the one above */
            column = columns - 1;
        }
        break;
    default:
        if (column == columns) {
            new_line(); /* wrap at the right edge */
        }
        grid[row][column] = (struct cell){c, colour};
        draw_cell(column, row, 0);
        column++;
        break;
    }
    draw_cursor(1);
    busy = 0;
}

void screen_set_colour(enum screen_colour new_colour)
{
    colour = (uint8_t)new_colour;
}

void screen_memory(uint64_t *base, uint64_t *size)
{
    *base = ready ? (uint64_t)fb.pixels : 0;
    *size = ready ? fb.size : 0;
}

struct screen_size screen_size(void)
{
    struct screen_size size = {0, 0, 0, 0};
    if (ready) {
        size = (struct screen_size){fb.width, fb.height, columns, rows};
    }
    return size;
}
