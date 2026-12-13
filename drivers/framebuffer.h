/*
 * framebuffer.h — finding the screen's memory (PRD 0009 SCR-2, PAR-4)
 *
 * A framebuffer is memory where each 32-bit word is one pixel on the screen,
 * line after line. Something else (the Pi's GPU, or a VM's virtual graphics
 * card) keeps sending it to the display. framebuffer_init() finds out where
 * it is and how it's laid out; drivers/screen.c draws into it.
 */
#ifndef DRIVERS_FRAMEBUFFER_H
#define DRIVERS_FRAMEBUFFER_H

#include <stdint.h>

struct framebuffer {
    uint32_t *pixels;         /* the top-left pixel */
    uint64_t size;            /* bytes, for the page tables */
    uint32_t width;           /* visible pixels per line */
    uint32_t height;          /* visible lines */
    uint32_t pixels_per_line; /* from one line to the next: can be more than width */
    int red_in_low_byte;      /* 1: byte 0 of a pixel is red (RGBX); 0: blue (BGRX) */
};

/* Find the board's framebuffer. Returns 0 and fills in *fb, or returns -1
 * and sets *problem to a short reason (or 0 if this boot simply has no screen
 * source, like QEMU's `make run`: then nothing is reported). */
int framebuffer_init(struct framebuffer *fb, const char **problem);

#endif /* DRIVERS_FRAMEBUFFER_H */
