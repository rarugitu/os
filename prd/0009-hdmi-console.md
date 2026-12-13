# 0009 — A console on the HDMI screen

- Status: Draft
- Owner: @rarugitu
- Milestone: M6 (Stick, Screen and USB), after 0008 (USB stick) and before 0010 (USB keyboard and mouse)
- Last updated: 2026-12-13

## Summary

On a Raspberry Pi 4, show Grazie on an **HDMI screen**. Everything that goes to the
serial console today also appears on the screen: the banner, the shell, the `fault`
reports and the crash dumps. The serial port keeps working too, so the tests and anyone
with an adapter see the same text (0008 D5).

The screen is a **framebuffer**: a block of memory where every pixel is a 32-bit colour,
and the GPU sends it to the monitor 60 times a second. Grazie asks the Pi's GPU firmware
for one through the **mailbox**, a small message-passing device between the ARM cores and
the VideoCore GPU. It then draws text into the framebuffer, character by character, from a
bitmap font. Keyboard input comes in 0010. Until then, you type over serial and the
screen mirrors it.

Teaching chapter: how a CPU talks to a co-processor (mailbox messages), what a
framebuffer is, drawing text from a font, and why caches matter when another device reads
your memory.

## Goals

- On a Pi 4B with a monitor attached, Grazie's output appears on the screen, readable
  from boot to the `>` prompt, and stays in step with the serial port.
- Crash dumps and `fault` reports appear on the screen too. A Pi with no serial adapter
  still tells you what went wrong.
- The screen code is small and readable: the mailbox, the framebuffer, and text drawing
  in about 450 lines plus the font.
- CI checks what's on the screen, not only the serial output, under QEMU `raspi4b`.

## Non-goals

- Graphics beyond text and the mouse pointer (0010): no windows, images or colours
  per character (beyond the accent colours, D4).
- Screens on QEMU `virt` and Parallels. They stay serial-only; their console has no screen
  part (SCR-8).
- Unicode. The font covers printable ASCII (0x20–0x7E); other bytes show as a box.
- ANSI escape sequences. Grazie's line editor only prints `\b \b`, `\r` and `\n` today, so
  the screen understands those and nothing more.
- Using the GPU to draw (no 2D or 3D acceleration). The CPU writes the pixels.

## How the Pi's screen works

```
 ARM core (Grazie)                         VideoCore GPU (firmware from the stick)
 ───────────────                           ──────────────────────────────────────
 1. builds a message in RAM:               
    "set 1920x1080, 32 bits per pixel,     
     allocate a framebuffer, tell me       
     the pitch"                            
 2. writes its address to the mailbox ───▶ 3. reads the message, sets up HDMI,
                                              reserves the framebuffer in its memory,
                                              writes the answers into the same message
 4. reads the reply from the mailbox  ◀─── 
 5. writes pixels to the framebuffer ─────▶ 6. sends them to the monitor, 60 times a second
```

- **Mailbox:** registers at `0xFE00_B880` (peripheral base `0xFE00_0000` + `0xB880`).
  Channel 8 is the "property" channel: messages made of *tags* such as `0x0004_8003` (set
  the physical size) or `0x0004_0001` (allocate the framebuffer).
- **Addresses:** the GPU sees memory through its own "bus" addresses. A message's address
  goes in as an ARM address (with the channel number in its low 4 bits). The framebuffer
  address comes back as a bus address: clear its top two bits (`& 0x3FFF_FFFF`) to get the
  ARM address. (To check: V2.)
- **Caches:** the message sits in cacheable RAM, but the GPU reads memory directly, so
  Grazie must **clean** the message's cache lines before sending it, and **invalidate**
  them before reading the reply. The framebuffer itself is mapped **normal non-cacheable**
  (a new MAIR slot). Pixels then go straight to memory, where the GPU scans them out.

## Design overview

```
kprintf / SYSCALL_WRITE
  └─ kernel/console.c: console_putc(c)
       ├─ uart_putc(c)                         every board, as today
       └─ screen_putc(c)                       boards with BOARD_HAS_SCREEN (the Pi 4)
            └─ drivers/screen.c                text grid: cursor, \r \n \b, wrap, scroll
                 ├─ draws glyphs from lib/font.c into the framebuffer
                 └─ drivers/framebuffer.c      asks the GPU for a framebuffer (mailbox)
                      └─ drivers/mailbox.c     sends a property message, waits for the reply
```

- **Text grid:** the screen keeps a copy of the characters on it, a `rows × columns`
  array of bytes (about 8 KiB). To scroll, it moves the grid up by one row and **redraws**
  the screen from the grid. That only writes to the framebuffer and never reads from it,
  and reading uncached memory is slow.
- **Font:** Spleen 8×16 (D2). At 1920×1080 that's 240 columns × 67 rows. On
  screens wider than 2,000 pixels, each pixel is drawn 2×2.
- **Mapping:** the framebuffer is mapped in the kernel's page tables as normal non-cacheable,
  kernel read/write, never executable, and never reachable from EL0.

## Requirements

| ID | Priority | Requirement |
|----|----------|-------------|
| SCR-1 | P0 | `drivers/mailbox.c` sends a property message on channel 8 and waits for the reply. It cleans the message's cache lines before sending and invalidates them before reading. A reply without the "success" code (`0x8000_0000`) or a timeout returns an error and never hangs. |
| SCR-2 | P0 | `drivers/framebuffer.c` asks for 32 bits per pixel and the display's current size (tag `0x0004_0003`), falling back to 1280×720 if it reports none (D3). It allocates the buffer and reads the pitch. If any step fails, it reports "no screen" and the kernel carries on, serial only. |
| SCR-3 | P0 | The framebuffer is mapped normal non-cacheable (a new MAIR slot), kernel-only and not executable. A user program can't reach it: `fault` tests must still fault on it. |
| SCR-4 | P0 | `drivers/screen.c` draws text: printable ASCII from the font, `\n` (new line, scrolling at the bottom), `\r` (start of line), `\b` (one left), and wrapping at the right edge. Other bytes draw as a box glyph. |
| SCR-5 | P0 | `kernel/console.c` sends every character to both the UART and the screen. The banner, `kprintf`, `SYSCALL_WRITE`, `fault` reports and crash dumps all appear on both. |
| SCR-6 | P0 | The screen starts early in `kmain`, right after the UART, so boot messages and early crashes show. The MMU-off part of the boot only uses the UART. |
| SCR-7 | P1 | The screen shows a visible cursor (an underline at the input position), so you can see where typing goes. |
| SCR-8 | P0 | Boards without a screen (`qemu-virt`, `parallels`) build no screen code: `BOARD_HAS_SCREEN` is `0`, and their size and behaviour don't change. |
| SCR-9 | P1 | `info` shows the screen: `Screen : 1920x1080, 32 bpp, 240x67 characters` (or `none`). |
| SCR-10 | P1 | `board/rpi4-config.txt` adds `hdmi_force_hotplug=1` (a screen switched on after boot still works) and `disable_splash=1`. Each line is commented. |
| SCR-11 | P1 | Colours (D4): light grey on black. The banner, `[user fault ...]` lines and crash dumps are drawn in colour, switched by a kernel-only call (`screen_set_colour()`), not by ANSI codes. Serial output is unchanged. |

### Testing

| ID | Priority | Requirement |
|----|----------|-------------|
| TST-15 | P0 | Under QEMU `raspi4b` (which emulates the mailbox framebuffer), the test runner reads the screen. `tests/run.py` gets a new step, `? <regex>`. It asks QEMU's monitor for a `screendump` and turns the pixels back into text by matching each 8×16 cell against the same font (`tools/screen_text.py`, exact match, no OCR). The regex must match one of the screen's lines. |
| TST-16 | P0 | `tests/screen.txt` checks that the banner, a shell command's output and a `fault` report show up on the screen. It also checks that 80 lines of output scroll, with the last line at the bottom. |
| TST-17 | P1 | A test kernel (`KERNEL_TEST=noscreen`) makes the mailbox reply fail, and checks that the kernel says "no screen" and the serial shell still works. |

## Acceptance criteria

- On a Pi 4B booted from the 0008 stick, with a 1080p monitor: the banner, the prompt, and
  everything typed over serial appear on the screen. A `fault kread` report appears on both.
- With no monitor attached, the Pi still boots and the serial shell works.
- CI: `tests/screen.txt` passes under QEMU `raspi4b`, on both toolchains. The `qemu-virt`
  and `parallels` builds don't grow.
- `make size`, `make loc` and `make lint` pass (M6 budgets, 0008 D6).

## Technical notes

- **T1, mailbox registers:** `READ` at `+0x00`, `STATUS` at `+0x18` (bit 30 = empty,
  bit 31 = full), `WRITE` at `+0x20`. Send: wait while full, then write `address | 8`.
  Receive: wait while empty, then read until the value is our address plus 8.
- **T2, one message for everything:** set physical size, set virtual size (the same), set
  depth 32, set pixel order (RGB), allocate the buffer (alignment 4096), get pitch. One
  round trip, all six answers in the same buffer.
- **T3, mapping at run time:** the framebuffer's address is only known after the GPU
  answers. If the screen is set up before the MMU turns on, its 2 MiB blocks can go into
  the first page tables. Otherwise `cpu/mmu.c` needs a small "map this device range" call
  (V3).
- **T4, speed:** redrawing a 1080p screen writes 8 MB. To non-cacheable memory with write
  combining, that's a few milliseconds, which is fine for a scroll. Drawing one character
  writes 512 bytes.
- **T5, font file:** `lib/font.c`: 95 glyphs × 16 bytes, one row of hex per glyph, plus
  the box glyph. Spleen's BSD 2-clause notice goes in the file header, and is listed in the README's licence section (D2).

## Alternatives considered

- **The firmware's own console** (`console=` on Linux): it doesn't exist. The Pi firmware
  only draws its rainbow splash; text is up to the OS.
- **A framebuffer the firmware sets up from `config.txt`**, passed in the device tree
  (`simple-framebuffer`). That saves the mailbox code, but Grazie doesn't read device trees,
  and the mailbox is the classic, documented way.
- **Cacheable framebuffer plus cache cleaning after each draw.** Faster reads, but every
  draw path then has to remember to clean. The text grid already avoids reads.
- **Hardware scrolling** (a virtual screen twice as tall, panned with the "set virtual
  offset" tag). It's faster, but harder to explain than "move the grid up, redraw".

## Decisions

| # | Question | Decision | Date |
|---|----------|----------|------|
| D1 | Is a screen required on the Pi? | **Yes: HDMI is required, and serial stays** (0008 D5). | 2026-12-13 |
| D2 | Font | **Spleen 8×16** (BSD 2-clause, compatible with MIT; its notice is kept in `lib/font.c`). Drawn 2×2 on screens wider than 2,000 pixels. | 2026-12-13 |
| D3 | Resolution | **The mode the firmware negotiated with the monitor** (tag `0x0004_0003`), or **1280×720** when it reports none. | 2026-12-13 |
| D4 | Colours | **Light grey on black, with the banner and fault and crash lines in colour**, through a kernel-only colour switch, not ANSI codes (SCR-11). | 2026-12-13 |

## Open questions

None. Q1–Q3 became D2–D4.

## Verification tasks

- [ ] V1: On a real Pi 4B, the mailbox framebuffer works with our firmware release
  (1.20260915) from a USB-booted stick. Check with and without `hdmi_force_hotplug`.
- [ ] V2: Bus-to-ARM address conversion on the Pi 4 (`& 0x3FFF_FFFF`), and what
  address the mailbox expects for the message (with or without the `0xC000_0000` alias).
- [ ] V3: Can the screen be set up before the MMU turns on (the mailbox works with caches
  off), so the framebuffer goes into the first page tables? Otherwise, add a run-time mapping call.
- [ ] V4: QEMU `raspi4b` honours the property tags we send (size, depth, pixel order), and
  `screendump` writes the same pixels we drew.
- [ ] V5: How long a full-screen redraw takes on the real Pi (target: under 20 ms).

## References

- Raspberry Pi firmware wiki, "Mailbox property interface": tags, request and response
  codes.
- `raspberrypi/firmware` and `raspberrypi/documentation`: `config.txt` HDMI options.
- Spleen font (BSD 2-clause), Terminus font (OFL): licences and glyph data.
- Arm ARM, "Memory types and attributes": normal non-cacheable vs device memory, and cache
  maintenance by address (`dc cvac`, `dc ivac`).

## Changelog

- 2026-12-13: Initial draft, following 0008's Q&A (D5).
- 2026-12-13: Q&A: decided D2–D4 (font, resolution, colours).
