# board/ — everything that differs between machines

Heniek runs on QEMU's `virt` machine and (from M4) on a Raspberry Pi 4. They
have the same kind of CPU but put their devices at different addresses and
reboot in different ways. All of those differences live here: every board file
offers the same names (`UART_BASE`, `init()`, `power_off()`, ...), and
`mod.rs` picks one of them, so no other file needs a `#[cfg]` for a particular board.

| File | What it does |
|------|--------------|
| `mod.rs` | **Start here.** Picks the board file for `make BOARD=...` (`--cfg board="..."`), and lists what each board must offer. |
| `qemu_virt.rs` | Addresses and clock speeds of QEMU's `virt` machine. Starts the UART; power goes through `psci.rs`. |
| `psci.rs` | Power off and reboot through PSCI firmware calls (QEMU virt and Parallels). |
| `parallels.rs` | Addresses in a Parallels Desktop VM (checked at boot by the EFI loader). The VM is started through UEFI: see `efi/`. |
| `rpi4.rs` | Addresses and clock speeds of the Raspberry Pi 4B. Connects the UART to GPIO 14/15; reboots and halts with the watchdog. |
| `rpi4_pcie.rs` | Switches on the Pi's PCI Express link to the VL805 USB controller, and has the GPU load the VL805's firmware. |
| `rpi4-config.txt` | The firmware's `config.txt`, put into the disk image by `make image` (and the folder by `make sdcard`). |
| `rpi4-firmware.sha256` | Which Pi firmware release to download, and the hash of every file. |

The Makefile picks the board with `make BOARD=<name>` (default `qemu-virt`).
The Makefile also holds the two numbers per board that the linker needs:
`KERNEL_BASE` (where the kernel is loaded) and `USER_BASE` (the shell's block).

## Running on a real Raspberry Pi 4

You need a **3.3 V** USB-to-serial adapter (never 5 V), and a USB stick or a microSD card.

1. `make image BOARD=rpi4`, then write `build/rpi4/heniek.img` to the stick or card with
   balenaEtcher, Raspberry Pi Imager, or `make usb DISK=/dev/diskN`. See
   [`docs/usb.md`](../docs/usb.md), which also covers the one-time USB-boot setup.
   (`make sdcard BOARD=rpi4` still makes a folder to copy onto a FAT32 card by hand.)
2. Wire the adapter to the 40-pin header: GND to pin 6, the adapter's TX
   to pin 10 (GPIO 15, the Pi's RX), and its RX to pin 8 (GPIO 14, the Pi's TX).
3. Open a terminal on the adapter at 115200 baud, e.g.
   `picocom -b 115200 /dev/ttyUSB0`, then power the Pi on.

Without the hardware, `make run BOARD=rpi4` runs the same image in QEMU's
emulated Pi 4 (`raspi4b`). QEMU has no PCIe there, so no USB either: Heniek says
`usb: no USB controller (no PCIe controller answered)`.

**A USB keyboard and mouse on the Pi** (PRD 0010) need no serial adapter at all, but
the adapter shows what happened if they don't work. A good boot prints:

```
pcie: link up, gen 2 x1
pcie: VL805 USB controller, firmware ........     (any number but 00000000)
usb: controller 1106:3483 at 01:00.0, N ports
usb: hub with 4 ports on port P                   (the Pi's own USB 2 hub)
usb: keyboard on port P.S                         (behind it, in a USB-A socket)
usb: keyboard and mouse on port P.T               (a mouse with a keyboard interface too)
```

`pcie: no link` or a firmware of `00000000` points at PCIe; a line about the device
itself (`usb: device on port P.S: ...`) points at USB. `make image BOARD=rpi4
USB_DEBUG=1` prints much more.
Raw hardware addresses live in the board files, each with a name: `pub const UART_BASE: u64 = ...` (PRD 0006 COM-4).
