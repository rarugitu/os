Heniek is a tiny educational operating system for 64-bit ARM. These files were built by
CI from the `main` commit named above, and passed all of its automated tests.

| File | For | What it is |
|------|-----|------------|
| `heniek-parallels.iso` | Parallels Desktop on an Apple Silicon Mac | A bootable CD image with the EFI loader and the kernel |
| `heniek-rpi4-usb.img.zip` | Raspberry Pi 4B, from a **USB stick** (or an SD card) | A complete disk image: unzip it, or let your flashing tool do it, and write it to the stick |
| `heniek-rpi4-sdcard.zip` | Raspberry Pi 4B, from an **SD card** you format yourself | The boot files: copy them onto a FAT32 SD card |
| `heniek-qemu-virt.elf` | QEMU's `virt` machine (Linux, Mac, Windows) | The kernel, as QEMU loads it |
| `SHA256SUMS` | checking a download | `shasum -a 256 -c SHA256SUMS` |

## Parallels Desktop (Mac)

1. **File > New... > Install Windows, Linux or macOS from an image file**, and choose
   `heniek-parallels.iso`. If Parallels can't detect an OS, pick "Other Linux".
2. Tick **Customize settings before installation**. Use 1 CPU and 256 MB, remove the
   network card, and set **Boot Order** to CD/DVD first.
3. Click **Continue**. Heniek's console appears in the VM window. Click into it and type
   `help`.

Optional: for a serial console in your terminal, add a **Serial Port** (Socket,
`/tmp/heniek-serial.sock`, Server). [docs/parallels.md](https://github.com/rarugitu/os/blob/main/docs/parallels.md) has the details.

## Raspberry Pi 4B from a USB stick (or an SD card)

1. Write `heniek-rpi4-usb.img.zip` to the stick with **balenaEtcher** or **Raspberry Pi
   Imager** (*Use Custom*, and say *No* to OS customisation). This erases the stick.
2. Take any SD card out of the Pi, plug in the stick, connect an HDMI screen and a USB
   keyboard, and power on. Older Pis may need their bootloader updated once to boot from
   USB.
3. Optional: for a serial console, use a **3.3 V** USB-to-serial adapter (never 5 V):
   GND to pin 6, the adapter's RX to pin 8 and its TX to pin 10, at 115200 baud.

The same image works on an SD card: write it there instead and leave the stick out.
Or unzip `heniek-rpi4-sdcard.zip` onto a FAT32-formatted card. [docs/usb.md](https://github.com/rarugitu/os/blob/main/docs/usb.md) covers
the bootloader update and what the LED blink codes mean.

## QEMU

```sh
qemu-system-aarch64 -M virt -cpu cortex-a72 -m 128M -nographic -kernel heniek-qemu-virt.elf
```

Quit with Ctrl-A, then x.

## Once it's running

Type `help` to list the commands. Try `info`, `peek 0x40200000`, `fault kread` (the
kernel catches a forbidden memory read), `mouse`, and `spin` followed by Ctrl+C.
