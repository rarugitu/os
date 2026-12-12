# 0004 — Raspberry Pi port

- Status: Draft (blocked on the board-choice decision)
- Owner: @rarugitu
- Milestone: M4 (Metal)
- Last updated: 2026-12-13

## Summary

Boot the same kernel on a real Raspberry Pi and reach the shell over a
USB-to-serial adapter, changing only the board layer, the linker script and the build
packaging. By M4 the kernel runs with the MMU on and the shell at EL0 (0005), so the
board layer must also describe the Pi's memory map for the page tables. This tests the claim from 0000 that board details live in one place.

## Goals

- Shell prompt on real hardware via GPIO 14/15 UART at 115200 baud.
- No `#ifdef BOARD_…` outside `board/` and the linker script.
- Iterate in QEMU's `raspi*` machine before using real hardware.

## Non-goals

- HDMI/framebuffer output, USB, SD-card driver, networking
- Multi-core (secondary cores stay parked by the firmware's armstub or by our own code)
- Building our own firmware or bootloader; we rely on the Pi's GPU firmware (`start*.elf`)

## Board choice (decision needed)

| Option | UART base (PL011) | QEMU machine | Notes |
|--------|-------------------|--------------|-------|
| **Pi 3B / 3B+** | `0x3F20_1000` | `raspi3b` (mature) | Cortex-A53. PL011 is wired to Bluetooth by default, so it needs `dtoverlay=disable-bt`. |
| **Pi 4B** | `0xFE20_1000` | `raspi4b` (QEMU ≥ 9.0) | Cortex-A72, same core as our QEMU `virt` target. Same `disable-bt` overlay. |
| Pi 5 | RP1 southbridge (different UART path) | none | Much more setup. **Not recommended** for M4. |

**Recommendation:** Pi 4B. It's widely available and uses the same CPU as the `virt` target, and QEMU can emulate it.
Pi 3B is the fallback if `raspi4b` emulation turns out to be unreliable. Both are ARMv8.0 (no PAN), which matches the assumptions in 0005.

## Requirements

| ID | Pri | Requirement |
|----|-----|-------------|
| RPI-1 | P0 | `BOARD=rpi4` (or `rpi3`) builds `kernel8.img`, a flat binary linked at `0x8_0000`. |
| RPI-2 | P0 | `board/rpi*/` provides the UART base, the UART clock, the RAM layout and `board_mem_regions[]` (0005 MMU-1). No other source file changes. |
| RPI-2a | P0 | Memory map: the kernel block is `0x0000_0000–0x001F_FFFF` (EL1 only; it also covers the firmware's spin-table area below `0x8_0000`), the user block is `0x0020_0000–0x003F_FFFF`, and the peripheral window is Device memory, EL1 only (`0xFE00_0000`, 24 MiB on Pi 4; `0x3F00_0000`, 16 MiB on Pi 3). |
| RPI-3 | P0 | The UART driver sets the PL011 baud divisors for 115200 from the firmware-provided UART clock (set `init_uart_clock` in `config.txt` to fix the value), and configures GPIO 14/15 for ALT0. |
| RPI-4 | P0 | The boot path handles entry at EL2 (BOOT-3 from 0001) and parks any core other than 0. |
| RPI-5 | P0 | `make sdcard` creates a `build/rpi*/boot/` directory with `kernel8.img` and a `config.txt` (`arm_64bit=1`, `enable_uart=1`, `dtoverlay=disable-bt`, `kernel=kernel8.img`, UART clock settings). It documents which firmware files to copy from the official firmware repo. |
| RPI-6 | P1 | `reboot` uses the BCM watchdog (PM_RSTC/PM_WDOG). `poweroff` halts the CPU, since the Pi has no software power-off without PSCI firmware. |
| RPI-7 | P1 | `make run BOARD=rpi4` boots the image in QEMU's `raspi4b` (or `raspi3b`) machine with the serial port on stdio. |
| RPI-8 | P0 | The M4 size budget from 0000 still holds (≤ 24 KiB). |

## Acceptance criteria

1. With an SD card prepared by `make sdcard`, a real Pi prints the banner and prompt in `picocom -b 115200` within 3 s of power-on.
2. Every shell command from 0002 and 0005 works on hardware. `reboot` resets the board and the banner appears again.
3. Every `fault KIND` (0005 SHU-4) restarts the shell on hardware without a kernel panic.
4. `git diff` between the `qemu-virt` and `rpi` board support touches only `board/`, `linker*.ld` and `Makefile`.

## Technical notes

- The firmware loads `kernel8.img` at `0x8_0000` and starts every core. On Pi 3 and Pi 4 the default
  armstub keeps the secondary cores in a spin table, and core 0 enters at EL2. We still check `MPIDR_EL1`
  to be safe.
- The PL011 is clocked from a firmware-managed clock. Fixing it with `init_uart_clock=48000000`
  in `config.txt` avoids having to talk to the mailbox to read it.
- The MMU is on (identity map, 0005). Peripheral addresses are physical ("ARM" addresses, not the "bus" addresses in the Broadcom docs).
  The UART must be mapped as Device memory, or the writes may be merged or reordered.
- Real hardware has real caches. Cache maintenance after loading the user program (0005 MMU-8) is easy to skip on QEMU, where it doesn't matter, but on the Pi skipping it shows up as random crashes.
- **Hardware needed:** a 3.3 V USB-to-TTL serial adapter. Never 5 V. Wire GND, TX→GPIO15 (RXD) and RX→GPIO14 (TXD).

## Risks & open questions

- [ ] **Decision:** Pi 4B or Pi 3B? (See the table above.)
- [ ] Is QEMU `raspi4b` emulation good enough to make our tests pass? If not, keep hardware testing manual.
- [ ] Should we add a minimal mailbox driver to read the UART clock instead of relying on `config.txt`? (Proposed: no, it costs bytes.)
- [ ] Licensing and redistribution of the Pi firmware files: don't commit them, download them instead?

## Changelog

- 2026-12-13: Initial draft.
- 2026-12-13: Moved to M4, after Isolation. Added the memory map for the MMU and the isolation checks on hardware.
