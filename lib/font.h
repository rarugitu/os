/*
 * font.h — the bitmap font for the screen (PRD 0009, D2)
 *
 * Every character is a small picture, FONT_WIDTH x FONT_HEIGHT pixels, stored
 * as one byte per row (lib/font.c explains the format). font_glyph() finds
 * the picture for a byte; bytes the font doesn't cover get a box.
 *
 * Read next: lib/font.c, then drivers/screen.c.
 */
#ifndef LIB_FONT_H
#define LIB_FONT_H

#include <stdint.h>

#define FONT_WIDTH  8  /* pixels per character, across: one byte per row */
#define FONT_HEIGHT 16 /* pixels per character, down: 16 rows */
#define FONT_FIRST  ' ' /* the first character in the font (0x20) */
#define FONT_LAST   '~' /* the last one (0x7e) */
#define FONT_GLYPHS (FONT_LAST - FONT_FIRST + 2) /* printable ASCII plus the box */

extern const uint8_t font_glyphs[FONT_GLYPHS][FONT_HEIGHT];

/* The 16 row bytes for character c: its own glyph, or the box (the last entry). */
static inline const uint8_t *font_glyph(char c)
{
    unsigned char code = (unsigned char)c;
    if (code < FONT_FIRST || code > FONT_LAST) {
        return font_glyphs[FONT_GLYPHS - 1];
    }
    return font_glyphs[code - FONT_FIRST];
}

#endif /* LIB_FONT_H */
