#!/usr/bin/env python3
"""
screen_text.py — read the text on a screenshot of Heniek's screen (PRD 0009 TST-15)

What it does
------------
Heniek draws text on the screen with one font (lib/font.rs), each character
in an 8x16-pixel cell, in a grid that starts at the top-left corner. So a
screenshot can be turned back into text exactly, without any guessing:

    1. cut the picture into 8x16 cells, row by row,
    2. for each cell, note which pixels are "ink" (anything not black),
    3. look that pattern up among the font's glyphs: a match is the character.

Colours don't matter (any non-black pixel is ink), and the cursor doesn't
either: it's drawn in the bottom pixel row of a cell, which is empty in every
glyph, so that row is ignored. A cell that matches nothing becomes "?".
Screens wider than 2,000 pixels are drawn at double size, as the kernel does.

Screenshots come from QEMU's `screendump` monitor command, as PPM files
(a tiny header, then 3 bytes per pixel: red, green, blue).

How it is used
--------------
The test runner (tests/run.py) calls it for `? REGEX` steps. By hand:

    python3 tools/screen_text.py screen.ppm

prints the screen's text, one line per row, with trailing spaces removed.

Standard library only; works with `python3 -I`.
"""

import os
import re
import sys

FONT_WIDTH, FONT_HEIGHT = 8, 16
ROWS_COMPARED = FONT_HEIGHT - 1  # the last pixel row holds only the cursor
WIDE_SCREEN = 2000  # wider than this: the kernel draws every font pixel as 2x2
FIRST_CHARACTER = 0x20  # the font starts at ' '
UNKNOWN = "?"

FONT_RS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "lib", "font.rs")
# One glyph per line in lib/font.rs: a Rust array of 16 bytes, [0x00,0x18,...],
GLYPH_LINE = re.compile(r"^\s*\[((?:0x[0-9a-fA-F]{2},?){16})\]")


def load_font(path=FONT_RS):
    """
    Read lib/font.rs and return {ink pattern: character}. A pattern is the
    glyph's first 15 rows, each as 8 bytes of 0 (paper) or 1 (ink).
    """
    patterns = {}
    index = 0
    with open(path, encoding="utf-8") as source:
        for line in source:
            found = GLYPH_LINE.match(line)
            if not found:
                continue
            rows = [int(value, 16) for value in found.group(1).rstrip(",").split(",")]
            key = b"".join(
                bytes((row >> (7 - bit)) & 1 for bit in range(FONT_WIDTH))
                for row in rows[:ROWS_COMPARED]
            )
            code = FIRST_CHARACTER + index
            # The last entry is the box for unprintable bytes: show it as "?".
            patterns.setdefault(key, chr(code) if code <= ord("~") else UNKNOWN)
            index += 1
    return patterns


def read_ppm(path):
    """Return (width, height, pixels) from a binary PPM file (P6, 8 bits per colour)."""
    with open(path, "rb") as image:
        data = image.read()
    # The header is four whitespace-separated words: P6, width, height, maximum value.
    words = data.split(maxsplit=4)
    if len(words) < 5 or words[0] != b"P6" or words[3] != b"255":
        raise ValueError(f"{path}: not an 8-bit binary PPM file")
    width, height = int(words[1]), int(words[2])
    pixels = words[4][: width * height * 3]
    return width, height, pixels


def ink_map(pixels):
    """
    One byte per pixel: 1 if the pixel isn't black, else 0. Done on whole
    rows of bytes at once (as big integers), which is far faster in Python
    than looking at pixels one by one.
    """
    to_bits = bytes([0] + [1] * 255)  # every non-zero byte becomes 1
    channels = [int.from_bytes(pixels[c::3].translate(to_bits), "big") for c in range(3)]
    combined = channels[0] | channels[1] | channels[2]
    return combined.to_bytes(len(pixels) // 3, "big")


def screen_lines(path, font=None):
    """The text on a screenshot, as a list of lines without trailing spaces."""
    font = font if font is not None else load_font()
    width, height, pixels = read_ppm(path)
    ink = ink_map(pixels)
    scale = 2 if width > WIDE_SCREEN else 1
    cell_width, cell_height = FONT_WIDTH * scale, FONT_HEIGHT * scale
    lines = []
    for top in range(0, height - cell_height + 1, cell_height):
        characters = []
        for left in range(0, width - cell_width + 1, cell_width):
            key = b"".join(
                ink[(top + row * scale) * width + left:
                    (top + row * scale) * width + left + cell_width:scale]
                for row in range(ROWS_COMPARED)
            )
            characters.append(font.get(key, UNKNOWN))
        lines.append("".join(characters).rstrip())
    return lines


def main():
    if len(sys.argv) != 2:
        sys.exit("usage: screen_text.py SCREENSHOT.ppm")
    print("\n".join(screen_lines(sys.argv[1])))


if __name__ == "__main__":
    main()
