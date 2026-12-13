# 0009 — A console on the screen: HDMI on the Pi, the window in Parallels

- Status: Implemented (2026-12-13); verified in Parallels (V7); checks on a real Pi open (V1, V2, V4, V5)
- Owner: @rarugitu
- Milestone: M6 (Stick, Screen and USB), after 0008 (USB stick) and before 0010 (USB keyboard and mouse)
- Last updated: 2026-12-13

## Summary

On a Raspberry Pi 4, show Heniek on an **HDMI screen**. Everything that goes to the
serial console today also appears on the screen: the banner, the shell, the `fault`
reports and the crash dumps. The serial port keeps working too, so the tests and anyone
with an adapter see the same text (0008 D5).

The screen is a **framebuffer**: a block of memory where every pixel is a 32-bit colour,
and the GPU sends it to the monitor 60 times a second. Heniek asks the Pi's GPU firmware
for one through the **mailbox**, a small message-passing device between the ARM cores and
the VideoCore GPU. It then draws text into the framebuffer, character by character, from a
bitmap font. Keyboard input comes in 0010. Until then, you type over serial and the
screen mirrors it.

**In Parallels too** (D5): the same console appears in the VM's window. There, the
framebuffer comes from the UEFI firmware instead of a GPU mailbox: the EFI loader asks the
firmware's **Graphics Output Protocol (GOP)** for it before saying goodbye, and hands the
details to the kernel in a small **boot info** record. Everything after that (text, font,
scrolling, colours) is the same code as on the Pi.

Teaching chapter: how a CPU talks to a co-processor (mailbox messages), what a
framebuffer is, drawing text from a font, and why caches matter when another device reads
your memory. And how a boot loader passes what it learned on to the kernel.

## Goals

- On a Pi 4B with a monitor attached, Heniek's output appears on the screen, readable
  from boot to the `>` prompt, and stays in step with the serial port.
- Crash dumps and `fault` reports appear on the screen too. A Pi with no serial adapter
  still tells you what went wrong.
- The screen code is small and readable: the mailbox, the framebuffer, and text drawing
  in about 450 lines plus the font.
- In a Parallels VM, the same console appears in the VM's window (PAR-1 to PAR-6).
- CI checks what's on the screen, not only the serial output: under QEMU `raspi4b` (the
  mailbox path) and under QEMU `virt` with UEFI firmware and a simple framebuffer (the GOP
  path).

## Non-goals

- Graphics beyond text and the mouse pointer (0010): no windows, images or colours
  per character (beyond the accent colours, D4).
- A screen on QEMU `virt` started without UEFI (`make run`): there's no firmware to ask
  for a framebuffer, so it stays serial-only (SCR-8). Started through the EFI loader with
  UEFI firmware, it gets the GOP screen like Parallels (TST-24).
- A driver for Parallels' own graphics device (virtio-gpu, or "Parallels Video"). Heniek
  only writes into the framebuffer the firmware set up, and leaves the device alone.
- Unicode. The font covers printable ASCII (0x20–0x7E); other bytes show as a box.
- ANSI escape sequences. Heniek's line editor only prints `\b \b`, `\r` and `\n` today, so
  the screen understands those and nothing more.
- Using the GPU to draw (no 2D or 3D acceleration). The CPU writes the pixels.

## How the Pi's screen works

```
 ARM core (Heniek)                         VideoCore GPU (firmware from the stick)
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
  Heniek must **clean** the message's cache lines before sending it, and **invalidate**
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

## The screen in Parallels: from GOP to the kernel

```
EFI loader (efi/loader.c), before ExitBootServices
  ├─ LocateProtocol(GOP) → current mode: width, height, pixels per line, pixel format,
  │                        framebuffer address and size
  ├─ picks the largest mode up to 1920×1080 (SetMode), if it's bigger than the current one
  └─ writes a boot info record at a fixed page just below the kernel:
       "HENIEKBI", version, framebuffer (address, size, width, height, stride, format),
       PCIe (ECAM address and buses, for 0010)
        ↓ x0 = the record's address, as the kernel is entered
kernel: cpu/boot.S keeps x0 → kmain(boot_info) → checks the address and the magic
  └─ drivers/framebuffer.c: on boards with BOARD_SCREEN_FROM_BOOT_INFO, takes the
     framebuffer from the record instead of asking the GPU mailbox
```

- **Why a record at a fixed address:** the kernel can't call UEFI (the firmware is gone
  after ExitBootServices), so the loader writes down what it learned. A fixed page just
  below `KERNEL_BASE` (claimed with `AllocateAddress`, like the kernel's own memory) is the
  simplest place both sides can agree on. The kernel only reads it if `x0` holds exactly
  that address **and** the record starts with the magic `HENIEKBI`. On the Pi and with
  `make run`, `x0` holds the device tree's address instead, so the check fails and nothing
  changes there.
- **What Parallels offers** (the loader's probe on an M5 Mac, V7): exactly one GOP mode,
  **1024×768, BGRX, 1024 pixels per line**, so 128 columns × 48 rows of 8×16 text. The
  framebuffer is at **`0x1000_0000`** (3 MiB): that's the memory window (BAR0) of the VM's
  virtio-gpu (`1af4:1050`), not RAM. We map it as normal non-cacheable and never program the
  device itself. Other projects report that it keeps showing after ExitBootServices (Linux's
  `efifb`, FreeBSD); the kernel's first screen write will confirm it (V7).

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
| SCR-8 | P0 | Boards without a screen source (`qemu-virt` started with `make run`) keep working serial-only, unchanged. Screen code is built only for boards with `BOARD_HAS_SCREEN` (`rpi4`, `parallels`, and `qemu-virt` when tested through the EFI loader). |
| SCR-9 | P1 | `info` shows the screen: `Screen : 1920x1080, 32 bpp, 240x67 characters` (or `none`). |
| SCR-10 | P1 | `board/rpi4-config.txt` adds `hdmi_force_hotplug=1` (a screen switched on after boot still works) and `disable_splash=1`. Each line is commented. |
| SCR-11 | P1 | Colours (D4): light grey on black. The banner, `[user fault ...]` lines and crash dumps are drawn in colour, switched by a kernel-only call (`screen_set_colour()`), not by ANSI codes. Serial output is unchanged. |

### Parallels (the GOP path)

| ID | Priority | Requirement |
|----|----------|-------------|
| PAR-1 | P0 | The EFI loader finds GOP (`LocateProtocol`) before ExitBootServices and reads the current mode. If a mode larger than the current one and at most 1920×1080 exists, it switches to the largest such mode. |
| PAR-2 | P0 | The loader writes a **boot info** record (`efi/boot_info.h`, shared with the kernel) on a page it claims just below `KERNEL_BASE`: magic `HENIEKBI`, a version, the framebuffer's address, size, width, height, pixels per line and pixel format, and (for 0010) the PCIe ECAM address and bus range from ACPI MCFG. It enters the kernel with `x0` = the record's address. |
| PAR-3 | P0 | `cpu/boot.S` keeps `x0` until `kmain`. The kernel uses the record only if `x0` is the expected address and the magic and version match; otherwise it behaves as if there were no record. |
| PAR-4 | P0 | The screen driver takes the framebuffer from the record on boards that say so (`BOARD_SCREEN_FROM_BOOT_INFO`), handles both RGBX and BGRX pixels, and treats "bit masks" or "BLT only" as "no screen". The mapping rules of SCR-3 apply. |
| PAR-5 | P0 | No GOP, or no usable mode: the loader says so on the VM window, writes "no framebuffer" in the record, and the kernel runs serial-only. |
| PAR-6 | P1 | The loader's own messages stay as they are; the kernel clears the screen when it takes it over, so the window then shows only Heniek's console. `docs/parallels.md` changes from "the window shows nothing" to "the window is the console". |

### Testing

| ID | Priority | Requirement |
|----|----------|-------------|
| TST-15 | P0 | Under QEMU `raspi4b` (which emulates the mailbox framebuffer), the test runner reads the screen. `tests/run.py` gets a new step, `? <regex>`. It asks QEMU's monitor for a `screendump` and turns the pixels back into text by matching each 8×16 cell against the same font (`tools/screen_text.py`, exact match, no OCR). The regex must match one of the screen's lines. |
| TST-16 | P0 | `tests/screen.txt` checks that the banner, a shell command's output and a `fault` report show up on the screen. It also checks that 80 lines of output scroll, with the last line at the bottom. |
| TST-17 | P1 | A test kernel (`KERNEL_TEST=noscreen`) makes the mailbox reply fail, and checks that the kernel says "no screen" and the serial shell still works. |
| TST-24 | P0 | The GOP path under QEMU `virt` with UEFI firmware (edk2) and `-device ramfb` (a plain framebuffer, like Parallels'): `tests/efi_screen.txt` checks the banner, a command's output and scrolling on the screen with the same `? <regex>` steps as TST-15. |

## Acceptance criteria

- On a Pi 4B booted from the 0008 stick, with a 1080p monitor: the banner, the prompt, and
  everything typed over serial appear on the screen. A `fault kread` report appears on both.
- With no monitor attached, the Pi still boots and the serial shell works.
- In a Parallels VM: the banner, the prompt and everything typed over the serial socket
  appear in the VM's window; `fault kread` reports appear there too.
- CI: `tests/screen.txt` passes under QEMU `raspi4b` and `tests/efi_screen.txt` under QEMU
  `virt` + edk2 + `ramfb`, on both toolchains. The `qemu-virt` kernel run with `make run`
  doesn't change.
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

## Implementation notes (M6, part 2)

What was built, and where it differs from the text above:

- **Files:** `drivers/mailbox.c` (SCR-1), `drivers/framebuffer.c` (SCR-2, PAR-4: both
  sources, chosen by `BOARD_SCREEN_FROM_MAILBOX` or `BOARD_SCREEN_FROM_BOOT_INFO` in the
  board header), `drivers/screen.c` (SCR-4, SCR-7, SCR-11), `lib/font.c` (generated by
  `tools/make_font.py` from Spleen 2.3.0), `efi/boot_info.h` and `kernel/boot_info.c`
  (PAR-2, PAR-3). There's no separate `BOARD_HAS_SCREEN`: every board has a screen
  source, and without one at run time the screen code does nothing (SCR-8).
- **Order at boot:** `kmain` reads the boot info and finds the screen right after
  `board_init`, before the banner and before the MMU (V3: yes, the mailbox works with the
  MMU and caches off). `mmu_init` then maps the framebuffer's 2 MiB blocks with the new
  MAIR slot 2 (`0x44`, normal non-cacheable), kernel-only and never executable (SCR-3). It
  panics if those blocks overlap anything already mapped.
- **Messages:** the boot log gains one line, `Screen: 1024x768 pixels, 128x48 characters.`,
  or `Screen: none (reason).` when a screen was expected but failed. Without any screen
  source (`make run`), nothing changes (SCR-8). `info` shows
  `Screen       : 1024x768, 32 bpp, 128x48 characters` or `none` (SCR-9), through four new
  fields at the end of `struct system_info`.
- **Grid and colours:** at most 240×80 characters (enough for 1920×1280); any larger screen
  leaves the rest black. Colours: light grey `#c0c0c0`, banner cyan `#5fd7ff`, user faults
  yellow `#ffd75f`, kernel crashes and panics red `#ff5f5f`. A `busy` flag keeps a crash
  inside the drawing code from drawing its own report: that one goes to serial only.
- **Cursor:** a one-pixel underline in the glyphs' bottom row, which is empty in every
  Spleen glyph, so the cursor never hides a letter and the tests can ignore it.
- **The Pi's pixel order:** we ask for "RGB", and QEMU's `raspi4b` then reads byte 0 of a
  pixel as red. A real Pi is still to be checked (V4).
- **Mailbox messages:** every tag gets room for two values, even those that need one, so
  one small `add_tag()` builds both messages. The first asks for the display size, the
  second sets everything up (T2).
- **The EFI loader** now claims memory from one page below `KERNEL_BASE` (the record's
  page) and passes `x0` through `efi/handoff.S`. It picks the GOP mode before printing
  anything, because changing modes clears the screen. Its messages changed: "starting
  Heniek." plus either "Its console: the serial port, and this screen (WxH) once it
  starts." or "No usable screen (GOP): ...". It also fills in the PCIe ECAM address and
  bus range from MCFG for 0010 (PCI-5). The loader is 4,627 bytes with clang and 4,491
  with GCC, within the 6 KiB budget (0008 D8).
- **Tests:** `? REGEX` steps in `tests/run.py` (TST-15). When a case file has them, the
  runner adds `-monitor unix:...` to the QEMU command, takes `screendump`s, and reads them
  with `tools/screen_text.py`. `\Z` anchors the bottom row, which is how TST-16 checks that
  the last of 80 rows sits just above the prompt. New case files: `tests/screen.txt`
  (TST-15, TST-16), `tests/noscreen.txt` with `KERNEL_TEST=noscreen` (TST-17), and
  `tests/efi_screen.txt` under edk2 with `-device ramfb` (TST-24). `tests/efi.txt` now
  also checks PAR-5 (no display device: "No usable screen", then `Screen: none`).
- **Not tested automatically:** that a user program can't reach the framebuffer (SCR-3).
  Its address differs per machine and run, so a case file can't name it; the mapping is
  kernel-only by construction (`FRAMEBUFFER_MEMORY` in `cpu/mmu.c`).
- **`config.txt`:** `hdmi_force_hotplug=1` and `disable_splash=1`, each with a comment (SCR-10).
- **New:** `make run-screen` opens QEMU with a window showing the screen: the Pi's
  emulated HDMI, or QEMU virt through UEFI with `ramfb`.
- **Sizes:** `kernel.bin` grows from 16.5 KB to 20.4 KB (budget 64 KiB); the kernel's
  memory, from 72 KiB to 112 KiB, mostly the 38 KiB text grid. Code lines: 3,193 of 5,500.

## Alternatives considered

- **The firmware's own console** (`console=` on Linux): it doesn't exist. The Pi firmware
  only draws its rainbow splash; text is up to the OS.
- **A framebuffer the firmware sets up from `config.txt`**, passed in the device tree
  (`simple-framebuffer`). That saves the mailbox code, but Heniek doesn't read device trees,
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
| D5 | Parallels | **The console also appears in the Parallels window**, in M6, at the owner's request. The framebuffer comes from the firmware's GOP through the EFI loader and a boot info record. The loader's budget rises to 6 KiB (0008 D8). | 2026-12-13 |

## Open questions

None. Q1–Q3 became D2–D4.

## Verification tasks

- [ ] V1: On a real Pi 4B, the mailbox framebuffer works with our firmware release
  (1.20260915) from a USB-booted stick. Check with and without `hdmi_force_hotplug`.
- [ ] V2: Bus-to-ARM address conversion on the Pi 4 (`& 0x3FFF_FFFF`), and what
  address the mailbox expects for the message (with or without the `0xC000_0000` alias).
- [x] V3: Yes: the screen is set up before the MMU turns on, and its blocks go into the
  first page tables (checked under QEMU, 2026-12-13; a real Pi is part of V1).
- [ ] V4: QEMU `raspi4b` honours the tags (640×480 by default, 32 bpp), and `screendump`
  shows exactly the pixels we drew (`tests/screen.txt`, 2026-12-13). With pixel order
  "RGB", QEMU reads byte 0 as red. **Still to check:** the colours on a real Pi (cyan
  banner, not yellow).
- [ ] V5: How long a full-screen redraw takes on the real Pi (target: under 20 ms).
- [x] V6: Under QEMU + edk2 + `ramfb`, the loader's probe (`LOADER_DEBUG=1`) sees GOP
  with 640×480, 800×600 and 1024×768 in BGRX. The loader switches to 1024×768, and
  `ramfb` keeps showing the framebuffer after ExitBootServices (`tests/efi_screen.txt`,
  2026-12-13).
- [x] V7: In Parallels (M5 Mac, 2026-12-13), the probe found one GOP mode, 1024×768 BGRX
  with 1024 pixels per line, and the framebuffer at `0x1000_0000`, 3 MiB, inside the
  virtio-gpu's BAR0. With build `152fb34` and the VM's default video device, the kernel
  reports `Screen: 1024x768 pixels, 128x48 characters.`, and the window keeps showing the
  framebuffer after ExitBootServices: it shows Heniek's console.

## References

- Raspberry Pi firmware wiki, "Mailbox property interface": tags, request and response
  codes.
- `raspberrypi/firmware` and `raspberrypi/documentation`: `config.txt` HDMI options.
- Spleen font (BSD 2-clause), Terminus font (OFL): licences and glyph data.
- UEFI Specification 2.10, section 12.9: the Graphics Output Protocol.
- FreeBSD and Parallels forum reports on Parallels ARM VMs: a single 1024×768 GOP mode,
  and `efifb` working when the virtio-gpu driver is kept away.
- Arm ARM, "Memory types and attributes": normal non-cacheable vs device memory, and cache
  maintenance by address (`dc cvac`, `dc ivac`).

## Changelog

- 2026-12-13: Verified in Parallels: the window shows Heniek's console (V7).
- 2026-12-13: Implemented (see "Implementation notes"); V3 and V6 checked, V4 partly.
- 2026-12-13: Initial draft, following 0008's Q&A (D5).
- 2026-12-13: Q&A: decided D2–D4 (font, resolution, colours).
- 2026-12-13: Recorded the Parallels probe: one 1024×768 BGRX mode, framebuffer at
  `0x1000_0000` in the virtio-gpu's BAR (V7, first half).
- 2026-12-13: Added the Parallels window as a second screen (D5, PAR-1 to PAR-6, TST-24),
  through GOP and a boot info record from the EFI loader.
