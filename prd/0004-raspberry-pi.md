# 0004 — Raspberry Pi port

- Status: Implemented (M4); the hardware acceptance check is still to do
- Owner: @rarugitu
- Milestone: M4 (Metal)
- Last updated: 2026-12-13

## Summary

Boot the same kernel on a real **Raspberry Pi 4B** and reach the shell over a
USB-to-serial adapter, changing only the board layer, the linker script and the build
packaging. By M4 the kernel runs with the MMU on and the shell at EL0 (0005), so the
board layer must also describe the Pi's memory map for the page tables. This tests the claim from 0000 that board details live in one place.

## Goals

- Shell prompt on real hardware via GPIO 14/15 UART at 115200 baud.
- No `#ifdef BOARD_…` outside `board/`.
- Iterate in QEMU's `raspi*` machine before using real hardware.

## Non-goals

- HDMI/framebuffer output, USB, SD-card driver, networking
- Multi-core (secondary cores stay parked by the firmware's armstub or by our own code)
- Building our own firmware or bootloader; we rely on the Pi's GPU firmware (`start*.elf`)

## Board choice: Pi 4B (decided, D1)

| Option | UART base (PL011) | QEMU machine | Notes |
|--------|-------------------|--------------|-------|
| **Pi 4B (chosen)** | `0xFE20_1000` | `raspi4b` (QEMU ≥ 9.0) | Cortex-A72, the same core as our QEMU `virt` target. The PL011 is wired to Bluetooth by default, so it needs `dtoverlay=disable-bt`. |
| Pi 3B / 3B+ (fallback) | `0x3F20_1000` | `raspi3b` (mature) | Cortex-A53. Only if `raspi4b` emulation is unusable *and* hardware testing is blocked. |
| Pi 5 | RP1 southbridge (different UART path) | none | Rejected: much more setup. |

The Pi 4B is ARMv8.0 (no PAN), which matches the assumptions in 0005.

## Requirements

| ID | Pri | Requirement |
|----|-----|-------------|
| RPI-1 | P0 | `BOARD=rpi4` builds `kernel8.img`, a flat binary linked at `0x8_0000`. |
| RPI-2 | P0 | `board/rpi4.h` and `board/rpi4.c` (0006 layout) provide the UART base, the UART clock, the RAM layout and `board_mem_regions[]` (0005 MMU-1). No other source file changes. |
| RPI-2a | P0 | Memory map: the kernel block is `0x0000_0000–0x001F_FFFF` (EL1 only; it also covers the firmware's spin-table area below `0x8_0000`), the user block is `0x0020_0000–0x003F_FFFF`, and the peripheral window `0xFE00_0000–0xFF7F_FFFF` (24 MiB) is Device memory, EL1 only. |
| RPI-3 | P0 | The UART clock is fixed at 48 MHz by `init_uart_clock=48000000` in `config.txt` (D2). The driver derives the 115200 baud divisors from the board constant `BOARD_UART_CLOCK` and configures GPIO 14/15 for ALT0. There is no mailbox driver. |
| RPI-4 | P0 | The boot path handles entry at EL2 (BOOT-3 from 0001) and parks any core other than 0. |
| RPI-5 | P0 | `make sdcard` creates `build/rpi4/boot/` with `kernel8.img`, a `config.txt` (`arm_64bit=1`, `enable_uart=1`, `dtoverlay=disable-bt`, `kernel=kernel8.img`, `init_uart_clock=48000000`) and the firmware files. |
| RPI-5a | P0 | The firmware files (`start4.elf`, `fixup4.dat`, `bcm2711-rpi-4-b.dtb`, `overlays/disable-bt.dtbo`) are **downloaded** by `make sdcard` from a pinned release tag of the official `raspberrypi/firmware` repo. The download is done by `tools/fetch_firmware.py`, which checks each file's SHA-256 against `board/rpi4-firmware.sha256` and fails the build on a mismatch. Downloads are cached in `build/`. Firmware is never committed (D3). The `config.txt` comes from the template `board/rpi4-config.txt`. |
| RPI-6 | P1 | `reboot` uses the BCM watchdog (PM_RSTC/PM_WDOG). `poweroff` halts the CPU, since the Pi has no software power-off without PSCI firmware. |
| RPI-7 | P1 | `make run BOARD=rpi4` boots the image in QEMU's `raspi4b` machine with the serial port on stdio. |
| RPI-8 | P0 | The M4 size budget from 0000 still holds (≤ 24 KiB). |

## Acceptance criteria

1. With an SD card prepared by `make sdcard`, a real Pi prints the banner and prompt in `picocom -b 115200` within 3 s of power-on.
2. Every shell command from 0002 and 0005 works on hardware. `reboot` resets the board and the banner appears again.
3. Every `fault KIND` (0005 SHU-4) restarts the shell on hardware without a kernel panic.
4. `git diff` between the `qemu-virt` and `rpi` board support touches only `board/` and the `Makefile`. The kernel load address reaches the single `linker.ld` via `--defsym` (0006 LAY-5).

## Technical notes

- The firmware loads `kernel8.img` at `0x8_0000` and starts every core. On the Pi 4 the default
  armstub keeps the secondary cores in a spin table, and core 0 enters at EL2. We still check `MPIDR_EL1`
  to be safe.
- The PL011 is clocked from a firmware-managed clock. Fixing it with `init_uart_clock=48000000`
  in `config.txt` avoids having to talk to the mailbox to read it.
- The MMU is on (identity map, 0005). Peripheral addresses are physical ("ARM" addresses, not the "bus" addresses in the Broadcom docs).
  The UART must be mapped as Device memory, or the writes may be merged or reordered.
- Real hardware has real caches. Cache maintenance after loading the user program (0005 MMU-8) is easy to skip on QEMU, where it doesn't matter, but on the Pi skipping it shows up as random crashes.
- **Hardware needed:** a 3.3 V USB-to-TTL serial adapter. Never 5 V. Wire GND, TX→GPIO15 (RXD) and RX→GPIO14 (TXD).

## Decisions

| # | Question | Decision | Date |
|---|----------|----------|------|
| D1 | Which Pi model? | **Pi 4B.** Pi 3B is a fallback only. | 2026-12-13 |
| D2 | How is the UART clock set? | **Fixed in `config.txt`** (`init_uart_clock=48000000`). No mailbox driver. | 2026-12-13 |
| D3 | How are the firmware files handled? | **Downloaded by `make sdcard`** from a pinned release, with SHA-256 checks. Never committed. | 2026-12-13 |

## Verification tasks (during M4)

- [x] V1: Is QEMU `raspi4b` good enough to run `make test BOARD=rpi4`? **Yes** (QEMU 10.0). It
  boots the raw `kernel8.img` at EL2, and the boot, reboot, isolation, system-call and
  crash cases all pass. CI runs them when the runner's QEMU has `raspi4b` and skips
  them with a notice otherwise. `shell.txt` stays QEMU-virt-only, because it types virt
  addresses.
- [x] V2: Pinned release `1.20260915`, with its hashes in `board/rpi4-firmware.sha256`.

## Implementation notes (M4)

- **poweroff** doesn't just halt the CPU (RPI-6). It does what Linux does on a Pi: a
  watchdog reset with the boot partition set to 63, which the firmware treats as "halt".
  On hardware the board stops. Under QEMU (`-no-reboot`) it ends QEMU, so `poweroff` can
  be tested on both boards.
- **Memory map:** instead of a `board_mem_regions[]` table (RPI-2), each board header
  defines `BOARD_DEVICE_BASE` / `BOARD_DEVICE_SIZE`, and the Makefile defines
  `KERNEL_BASE` / `USER_BASE`. Both boards need exactly one device window, so a table
  would be extra code with no benefit. The kernel and user blocks follow from the two
  base addresses.
- `drivers/watchdog.c` is new, besides `board/` and the Makefile, as RPI-6 implies. No
  other kernel file changed for the port. The UART driver gained one board-neutral
  improvement: it waits for the transmitter to go idle before reprogramming.
- Not yet verified on real hardware: acceptance criteria 1 to 3 need a Pi 4 and a
  serial adapter.

## Changelog

- 2026-12-13: Initial draft.
- 2026-12-13: Moved to M4, after Isolation. Added the memory map for the MMU and the isolation checks on hardware.
- 2026-12-13: Decided D1–D3 (Pi 4B, fixed UART clock, firmware downloaded and checked). Removed the Pi 3 specifics.
- 2026-12-13: Paths now follow the flat layout in 0006 (`board/rpi4.*`, one `linker.ld`).
- 2026-12-13: Implemented in M4 and tested in QEMU `raspi4b`. V1 and V2 are done; see the implementation notes.
