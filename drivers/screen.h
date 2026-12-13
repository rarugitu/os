/*
 * screen.h — a text console on the framebuffer (PRD 0009 SCR-4 to SCR-11)
 *
 * The kernel prints to the screen exactly what it prints to the serial port
 * (kernel/console.c calls screen_putc for every character). On boards or
 * boots without a screen, every function here quietly does nothing.
 */
#ifndef DRIVERS_SCREEN_H
#define DRIVERS_SCREEN_H

#include <stdint.h>

/* The text colours (D4, SCR-11). Only the kernel switches them; programs
 * can't, and the serial output never changes. */
enum screen_colour {
    COLOUR_NORMAL,  /* light grey: almost everything */
    COLOUR_BANNER,  /* cyan: the "Heniek ..." line at boot */
    COLOUR_WARNING, /* yellow: [user fault ...] reports */
    COLOUR_ERROR,   /* red: kernel crashes and panics */
};

/* Find the framebuffer and clear it. Call early, before the MMU is on. */
void screen_init(void);

/* Print one line saying what screen we got, or why there is none. */
void screen_print_status(void);

/* Draw one character at the cursor: printable ASCII, '\n', '\r' or '\b'. */
void screen_putc(char c);

/* Draw from now on in this colour. */
void screen_set_colour(enum screen_colour colour);

/* Where the framebuffer is, for the page tables: size 0 if there's no screen. */
void screen_memory(uint64_t *base, uint64_t *size);

/* The screen's size in pixels and in characters: all 0 if there's no screen. */
struct screen_size {
    uint32_t width, height;   /* pixels */
    uint32_t columns, rows;   /* characters */
};
struct screen_size screen_size(void);

/* Show the mouse pointer, a pointing hand, with its fingertip at pixel
 * (x, y), or hide it (PRD 0010 HID-4). */
void screen_pointer(int x, int y, int visible);

#endif /* DRIVERS_SCREEN_H */
