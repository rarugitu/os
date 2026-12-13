# board/ — everything that differs between machines

Grazie runs on QEMU's `virt` machine and (from M4) on a Raspberry Pi 4. They
have the same kind of CPU but put their devices at different addresses and
reboot in different ways. All of those differences live here, behind the
interface in `board.h`, so no other file needs `#ifdef`s for a particular board.

| File | What it does |
|------|--------------|
| `board.h` | **Start here.** The interface every board implements. |
| `qemu-virt.h` | Addresses and clock speeds of QEMU's `virt` machine. |
| `qemu-virt.c` | Starts the UART; power goes through `psci.c`. |
| `psci.c` | Power off and reboot through PSCI firmware calls (QEMU virt and Parallels). |
| `parallels.h` | Addresses in a Parallels Desktop VM (checked at boot by the EFI loader). |
| `parallels.c` | Starts the UART. The VM is started through UEFI: see `efi/`. |
| `rpi4.h` | Addresses and clock speeds of the Raspberry Pi 4B. |
| `rpi4.c` | Connects the UART to GPIO 14/15; reboots and halts with the watchdog. |
| `rpi4-config.txt` | The firmware's `config.txt`, put into the disk image by `make image` (and the folder by `make sdcard`). |
| `rpi4-firmware.sha256` | Which Pi firmware release to download, and the hash of every file. |

The Makefile picks the board with `make BOARD=<name>` (default `qemu-virt`).
The Makefile also holds the two numbers per board that the linker needs:
`KERNEL_BASE` (where the kernel is loaded) and `USER_BASE` (the shell's block).

## Running on a real Raspberry Pi 4

You need a **3.3 V** USB-to-serial adapter (never 5 V), and a USB stick or a microSD card.

1. `make image BOARD=rpi4`, then write `build/rpi4/grazie.img` to the stick or card with
   balenaEtcher, Raspberry Pi Imager, or `make usb DISK=/dev/diskN`. See
   [`docs/usb.md`](../docs/usb.md), which also covers the one-time USB-boot setup.
   (`make sdcard BOARD=rpi4` still makes a folder to copy onto a FAT32 card by hand.)
2. Wire the adapter to the 40-pin header: GND to pin 6, the adapter's TX
   to pin 10 (GPIO 15, the Pi's RX), and its RX to pin 8 (GPIO 14, the Pi's TX).
3. Open a terminal on the adapter at 115200 baud, e.g.
   `picocom -b 115200 /dev/ttyUSB0`, then power the Pi on.

Without the hardware, `make run BOARD=rpi4` runs the same image in QEMU's
emulated Pi 4 (`raspi4b`).
Only `board/*.h` files may contain raw hardware addresses (PRD 0006 COM-4).
