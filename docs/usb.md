# Booting a Raspberry Pi 4 from a USB stick

Grazie can boot a Raspberry Pi 4B from a USB stick (or an SD card) written from one
disk image, `grazie.img`. You don't need to format anything or copy files by hand: the
image already is the finished disk (PRD 0008).

## What you need

- A Raspberry Pi 4B and its power supply.
- A USB stick. Any size from 64 MB up works, and everything on it will be erased.
- A **3.3 V** USB-to-serial adapter (never 5 V), wired as in
  [`board/README.md`](../board/README.md). Until M6's screen and keyboard support
  arrives (PRDs 0009 and 0010), the serial port is Grazie's only console.

## 1. Build the image

```sh
make image BOARD=rpi4
```

This writes `build/rpi4/grazie.img` (64 MiB) and `build/rpi4/grazie.img.zip` (about
1.4 MiB). The first time, it also downloads the Pi's firmware and checks it against
`board/rpi4-firmware.sha256`. CI builds the `.zip` on every push too (the
`grazie-kernel` artifact), if you'd rather not build at all.

## 2. Write it to the stick

Pick whichever you like. All three write the same bytes.

**balenaEtcher** (macOS, Windows, Linux): *Flash from file* → `grazie.img` (or the
`.zip`) → *Select target* → your stick → *Flash!*

**Raspberry Pi Imager:** *Choose Device* → Raspberry Pi 4 → *Choose OS* → *Use Custom*
→ `grazie.img` → *Choose Storage* → your stick → *Next*. Say *No* to "OS
customisation": Grazie has no settings to customise.

**One command on a Mac:**

```sh
make usb                      # lists the external disks, so you can find your stick
make usb DISK=/dev/disk4      # writes it (use the number from the list)
```

`make usb` refuses internal disks, the disk the Mac runs from, partitions, and disks
over 256 GB (`FORCE=1` allows those big ones only). It shows the disk's name and size
and asks you to type its identifier. Then it prints and runs the plain commands,
which you can also type yourself:

```sh
diskutil list external                        # find your stick: /dev/diskN
diskutil unmountDisk /dev/disk4
sudo dd if=build/rpi4/grazie.img of=/dev/rdisk4 bs=4m   # rdisk: the fast "raw" device
sync
diskutil eject /dev/disk4
```

While `dd` runs, press **Ctrl-T** to see how far it got. On Linux, `make usb
DISK=/dev/sdX` does the same with `lsblk` and `dd ... conv=fsync status=progress`.

## 3. Once per Pi: let it boot from USB

The Pi 4 boots using a small bootloader stored in an EEPROM chip on the board. Since
the September 2020 bootloader release, the default **boot order** is: SD card, then
USB, then try again. If your Pi is older, or has never been updated, update its
bootloader once:

1. In Raspberry Pi Imager: *Choose OS* → *Misc utility images* → *Bootloader (Pi 4
   family)* → *USB Boot*, and write it to a spare SD card.
2. Put that card in the Pi and power on. After about 10 seconds the green LED blinks
   steadily: done. Power off and remove the card.

## 4. Boot

1. **Take the SD card out.** The Pi tries the SD slot first.
2. Plug the stick into any of the four USB ports.
3. Open a terminal on the serial adapter at 115200 baud (e.g. `picocom -b 115200
   /dev/tty.usbserial-*` on a Mac), then power the Pi on.

You'll see the same as under QEMU:

```
Grazie 23910dd (EL1, timer 54000000 Hz)
(started at EL2, dropped to EL1)
MMU on: kernel memory is protected from user programs.
Type 'help' for commands.
>
```

The same image also works on an SD card: write it there instead, and leave the stick out.

## When something goes wrong

If the Pi can't boot, the bootloader blinks the green LED in a pattern: some **long**
blinks, then some **short** ones, repeated. These are the ones you're most likely to see
(the full list is in the Raspberry Pi documentation, "LED warning flash codes"):

| Long, short | Meaning | What to check |
|-------------|---------|---------------|
| 0, 4 | `start4.elf` not found | Was the image written completely? Write it again. |
| 0, 7 | `kernel8.img` not found | As above. |
| 2, 1 | The partition isn't FAT | Is it our image? Some tools "repair" sticks: write it again. |
| 4, 4 | Unsupported board | Grazie's image is for the Pi 4B (and the Pi 400, untested). |

| What you see | What to check |
|--------------|---------------|
| No LED activity on the stick, rainbow screen or nothing | The bootloader may be too old to boot USB: do step 3. |
| The Pi boots something else | An SD card is still in the slot. |
| Nothing on the serial terminal | The wiring (TX ↔ RX crossed, GND connected), 115200 baud, a **3.3 V** adapter. |
| Garbage on the serial terminal | The baud rate, or `config.txt` changed by hand (`init_uart_clock` must stay). |

## How it works

`tools/make_disk_image.py` builds the image with the Python standard library only:

- **sector 0:** an MBR partition table with one bootable FAT32 partition;
- **1 MiB onwards:** a FAT32 file system called `GRAZIE`, holding the same files as
  `make sdcard`'s folder.

The boot ROM reads the bootloader from the EEPROM. The bootloader finds that partition
on the stick and loads the GPU firmware (`start4.elf`). The GPU firmware reads
`config.txt`, loads `kernel8.img` to address `0x80000`, and starts the ARM cores there:
at `cpu/boot.S`, exactly as from an SD card. The guided tour's chapter 6 walks through it.
