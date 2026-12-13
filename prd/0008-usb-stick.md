# 0008 — Booting from a USB stick

- Status: Implemented (M6, part 1 of 3); the check on a real Pi is still to do
- Owner: @rarugitu
- Milestone: M6 (Stick, Screen and USB), together with 0009 (HDMI console) and 0010 (USB keyboard and mouse)
- Last updated: 2026-12-13

## Summary

Make Heniek boot on real hardware from a **USB stick**. `make` builds one ready-to-write
**disk image** (`heniek.img`). You put it on a stick with a tool you may already have
(**balenaEtcher** or **Raspberry Pi Imager**), or with **one command on macOS**. Then you
plug the stick in and power on.

Today a real Raspberry Pi needs an SD card, prepared by copying files from
`build/rpi4/boot/` onto a card you formatted yourself (M4, `make sdcard`). A disk image is
simpler to use:

- **One file, written in one step,** with tools that check what they wrote.
- **The same image works on a USB stick and on an SD card.** The Pi 4's boot ROM reads
  both the same way.
- **No formatting, no copying, no forgotten `config.txt`.** The image is already the
  finished disk.

This PRD doesn't change the kernel. It is the boot-medium part of M6, about the image and the host tooling: a disk image
writer in `tools/`, a safe "write it to that stick" command, and docs. The teaching chapter
covers what's on a boot disk: a partition table, a FAT file system, and how firmware finds
the files to start.

## Goals

- **`make image`** builds `build/rpi4/heniek.img`, a raw disk image that boots a
  Raspberry Pi 4 from a USB stick or an SD card.
- **Existing tools write it without any conversion:** balenaEtcher, Raspberry Pi Imager
  ("Use custom"), or `dd`.
- **A one-liner on macOS:** `make usb DISK=/dev/disk4`. It writes the image and checks
  that the disk is an external, removable one before touching it. The docs also show the
  plain `diskutil` + `dd` one-liner it runs, so you can see there's no magic.
- The image is built **with the Python standard library only**, like the M5 boot ISO, so
  nothing extra needs installing on a Mac.
- CI builds the image, checks its structure, and boots the kernel taken back out of it.
- No kernel changes in this PRD. The screen and the keyboard are 0009 and 0010, and
  M6's budgets (D6) cover all three.

## Non-goals

- **Booting an Apple Silicon Mac itself from the stick.** Macs with Apple chips only start
  operating systems signed by Apple, or ones installed through Apple's boot policy tools
  (as Asahi Linux does, with its own m1n1 loader). A USB stick can't do that. Heniek on a
  Mac stays in Parallels (M5) or QEMU.
- **The screen and keyboard console.** These are in the same milestone but get their own
  PRDs: [0009](0009-hdmi-console.md) (HDMI) and [0010](0010-usb-input.md) (USB keyboard and
  mouse).
- **Machines other than the Pi 4** (D2), such as ARM64 PCs with UEFI.
- **Heniek reading the stick.** The stick only carries the boot files. Heniek still has no
  disk driver.
- **x86 PCs and Intel Macs.** Heniek is AArch64 only.
- **Pi 3 and older.** They boot from USB differently (an OTP bit), and M4 targets the Pi 4B.

## How a Raspberry Pi 4 boots from USB

```
power on
  └─ boot ROM (in the chip)
       └─ bootloader in the board's EEPROM          tries the media in BOOT_ORDER,
            │                                       default 0xf41: SD card, then USB, then repeat
            └─ finds the first FAT partition on the USB stick
                 └─ start4.elf + fixup4.dat (GPU firmware, from the stick)
                      └─ reads config.txt, loads kernel8.img to 0x80000
                           └─ Heniek (cpu/boot.S), same as from an SD card
```

- Since the EEPROM bootloader release of September 2020, the Pi 4's default boot order
  includes USB mass storage. Boards that left the factory earlier, or never had their
  EEPROM updated, need a one-time update. Raspberry Pi Imager does it: "Misc utility images
  > Bootloader > USB Boot", written to an SD card and booted once. (To be confirmed: V2.)
- With the default order, the **SD card is tried first**, so the SD slot must be empty.
- The files on the stick are exactly the ones `make sdcard` produces today: the firmware
  (fetched and checked against `board/rpi4-firmware.sha256`), `config.txt`, and
  `kernel8.img`.

## Design overview

```
make image BOARD=rpi4
  ├─ kernel8.img                    (unchanged M4 build)
  ├─ firmware files                 (tools/fetch_firmware.py, SHA-256 checked, cached)
  ├─ config.txt                     (board/rpi4-config.txt)
  └─ tools/make_disk_image.py
        writes build/rpi4/heniek.img:
          sector 0          MBR partition table, one entry: type 0x0C (FAT32 LBA), bootable
          1 MiB onwards     FAT32 file system "HENIEK", holding the files above

make usb DISK=/dev/disk4          (macOS; Linux: DISK=/dev/sdX)
  └─ tools/write_image.py: checks the disk, asks you to confirm, unmounts it,
     writes the image with dd to the raw device, syncs, ejects
```

- **Why one partition at 1 MiB:** it's what Raspberry Pi OS images use, and every tool and
  OS handles it. FAT32 rather than FAT16 because macOS, Windows and the Pi bootloader all
  handle FAT32 best. Its minimum size (about 33 MiB with 512-byte clusters) still makes a
  small image: 64 MiB, mostly empty, compressible to under 3 MiB (T2).
- **Why MBR, not GPT:** the Pi bootloader has read MBR since the first USB-boot release.
  GPT support came later. MBR also takes less code to write.
- **One image for USB and SD:** nothing in it depends on the medium. `make sdcard`'s
  folder of files stays as a fallback (D3).

## Requirements

### Disk image

| ID | Priority | Requirement |
|----|----------|-------------|
| IMG-1 | P0 | `make image BOARD=rpi4` builds `build/rpi4/heniek.img`: an MBR with one bootable FAT32 (type `0x0C`) partition, starting at 1 MiB, labelled `HENIEK`. It holds the checked firmware files, `config.txt` and `kernel8.img`. |
| IMG-2 | P0 | The image is written by `tools/make_disk_image.py`, using only the Python standard library. It also works on macOS without Homebrew, apart from the toolchain. |
| IMG-3 | P0 | The same image boots a Pi 4B from a USB stick (USB 2 or USB 3 port) and from an SD card. |
| IMG-4 | P1 | `make image` also writes `heniek.img.zip` (Python's `zipfile`): a small download for CI artifacts. Etcher and Raspberry Pi Imager read the `.zip` directly. |
| IMG-5 | P1 | Building twice gives a byte-identical image: fixed timestamps, volume ID and ordering. Then CI artifacts and checksums are reproducible. |

### Writing it to a stick

| ID | Priority | Requirement |
|----|----------|-------------|
| WR-1 | P0 | `docs/usb.md` shows three ways: **balenaEtcher**, **Raspberry Pi Imager** ("Choose OS > Use custom"), and the **macOS one-liner**. All three take `heniek.img` or `heniek.img.zip` as built. |
| WR-2 | P0 | `make usb DISK=/dev/diskN` (macOS) writes the image through `tools/write_image.py`. It runs `diskutil unmountDisk`, then `sudo dd` to the raw device `/dev/rdiskN` (much faster than `/dev/diskN`), then `sync` and `diskutil eject`. |
| WR-3 | P0 | **Safety:** `write_image.py` refuses unless `diskutil info` says the disk is a whole disk, external, and removable or ejectable. It also refuses the boot disk and anything larger than 256 GB (`FORCE=1` overrides only the size check). It shows the disk's name and size and asks you to type its identifier to continue. Without `DISK=`, it lists the external disks (`diskutil list external`) and stops. |
| WR-4 | P1 | On Linux, the same command works with `DISK=/dev/sdX`. It uses `lsblk` for the checks (removable, not mounted as `/`) and `dd ... conv=fsync status=progress`. |
| WR-5 | P1 | `make usb` prints the exact commands it runs before it runs them, so learners see the plain one-liner (WR-1). |

### One-time Pi setup and docs

| ID | Priority | Requirement |
|----|----------|-------------|
| DOC-1 | P0 | `docs/usb.md` covers: checking or updating the Pi's EEPROM for USB boot (Raspberry Pi Imager's "Bootloader > USB Boot"), leaving the SD slot empty, the serial adapter wiring (linking to `board/README.md`), and what you should see. |
| DOC-2 | P0 | A troubleshooting table: what the Pi's green LED blink codes mean, and what to check when nothing appears on the serial port. |
| DOC-3 | P1 | Tour chapter 6: partition tables, FAT, and how each boot stage finds the next. |

### Testing in CI

| ID | Priority | Requirement |
|----|----------|-------------|
| TST-11 | P0 | CI builds `heniek.img` for both toolchains and checks it with independent tools, not with our own code. `sfdisk --dump` (or Python reading the MBR) checks the partition table, `fsck.vfat -n` checks the file system, and `mtools` lists the files. |
| TST-12 | P0 | CI copies `kernel8.img` back out of the image (`mcopy`), checks it's byte-identical to the build, and boots it in QEMU `raspi4b` with the existing Pi test cases. |
| TST-14 | P1 | `write_image.py`'s safety checks have tests that feed it recorded `diskutil info -plist` outputs (internal disk, a 1 TB external disk, a USB stick) and check that it refuses or accepts correctly. Nothing is written during these tests. |

## Acceptance criteria

- On a Mac, after `make image BOARD=rpi4`, any of the three ways in WR-1 writes the
  stick. A Pi 4B with an empty SD slot boots from it to the `>` prompt on the serial
  console, and `make test`'s Pi cases pass when typed by hand.
- The same `heniek.img` written to an SD card also boots.
- `make usb` refuses the Mac's internal disk and a large external disk. With a USB stick, it
  writes and ejects it after you confirm.
- CI is green: the image's structure and file system pass the checks, and the kernel taken
  out of the image passes the QEMU `raspi4b` tests on both toolchains.
- `make size`, `make loc` and `make lint` pass (M6 budgets, D6).

## Technical notes

- **T1, FAT32 layout:** 512-byte sectors, 1 sector per cluster, 32 reserved sectors
  (boot sector at 0, FSInfo at 1, backup boot sector at 6), 2 FATs, root directory in
  cluster 2. The partition spans 64 MiB − 1 MiB = 63 MiB: 129,024 sectors, about 128,000
  clusters. That is safely above FAT32's 65,525-cluster minimum, so every tool recognizes it
  as FAT32. There is one subdirectory, `overlays/` (for `disable-bt.dtbo`).
- **T2, size on disk:** the 64 MiB image is mostly zeros. The `.zip` is under 3 MiB.
  `dd` writes all 64 MiB, which takes a few seconds on any stick.
- **T3, long file names:** `bcm2711-rpi-4-b.dtb` and `disable-bt.dtbo` don't fit FAT's 8.3
  names, and the firmware looks them up by their long names. So the FAT writer also writes
  VFAT long-name entries (each with the checksum of its short name): about 40 lines of
  Python. The M5 FAT12 writer only needed 8.3 names (`EFI`, `BOOT`, `BOOTAA64.EFI`).
- **T4, macOS `dd`:** `bs=4m` (lowercase on macOS), `/dev/rdiskN` for raw speed.
  Ctrl-T shows progress (SIGINFO). `status=progress` exists on recent macOS only (V4).
- **T5, why not `hdiutil`/`newfs_msdos`:** they're macOS-only and wouldn't run in CI (Linux),
  and they add timestamps that make images differ build to build (IMG-5).

## Implementation notes (M6, part 1)

- **A separate script:** the disk image is written by a new `tools/make_disk_image.py`,
  rather than a `--disk` mode of `make_boot_image.py` (the M5 ISO writer). Each script
  has one job, and the FAT32 code with long names reads better on its own.
- **`make image-check`** (TST-11, TST-12): `sfdisk --dump` finds one bootable type-`c`
  partition at 2048 sectors, 129,024 long. `fsck.vfat -n` finds no problems. Every boot
  file read back with `mcopy` is byte-identical. A second build is byte-identical (IMG-5).
  The `kernel8.img` taken from the image passes the Pi cases under QEMU `raspi4b`. CI runs
  it on both toolchains and uploads `heniek.img.zip` (about 1.4 MiB).
- **`make usb`** (WR-2 to WR-5) was tested through its unit tests (TST-14, 11 cases: a
  stick, the internal disk, an APFS container, a partition, big disks, on macOS and
  Linux). It wasn't run against a real stick here: no Mac and no USB devices in the
  build sandbox.
- **Long names everywhere:** every file gets VFAT long-name entries, even names that fit
  8.3 (`config.txt`), so lower-case names look right on every OS.
- **Budgets:** no kernel change. `MILESTONE` is now M6, so `make size` and `make loc`
  check against 64 KiB and 5,500 lines (D6).

## Alternatives considered

- **Keep `make sdcard` only, and tell people to copy the folder onto a FAT32 stick.** This
  works today with no code, but it's the error-prone path the request wants to replace:
  formatting, partition scheme, hidden macOS files, a missing file.
- **A hybrid ISO (like Linux live images).** That suits UEFI PCs, but the Pi bootloader
  doesn't read ISO 9660, so the image would need an MBR with a FAT partition anyway.
- **GPT instead of MBR.** More modern, but it needs newer Pi EEPROMs and more code.
- **Raspberry Pi network boot or `rpiboot` over USB-C.** Interesting, but these need a
  second machine running a server, which is the opposite of "plug in and go".
- **UEFI firmware for the Pi 4 (the community `RPi4` edk2 port) plus the M5 loader.** That
  gives one boot path for the Pi and Parallels, but adds a large third-party firmware and
  ACPI-vs-device-tree differences. It could become a later PRD.

## Decisions

| # | Question | Decision | Date |
|---|----------|----------|------|
| D1 | What should M6 add? | **Booting from a USB stick.** Writing the stick uses existing tools (balenaEtcher) or a one-liner on macOS, at the owner's request. | 2026-12-13 |
| D2 | Which machines boot the stick? | **The Raspberry Pi 4B only**, with its own firmware. ARM64 UEFI PCs would need a "generic UEFI" board and kernel changes. An Apple Silicon Mac can't boot it at all. | 2026-12-13 |
| D3 | What happens to `make sdcard`? | **It stays as a fallback.** The image is the recommended way, for USB and SD alike. | 2026-12-13 |
| D4 | How much tooling for writing the stick? | **`make usb DISK=...` with safety checks (WR-2, WR-3), plus docs** for balenaEtcher, Raspberry Pi Imager and the plain `diskutil` + `dd` one-liner. | 2026-12-13 |
| D5 | Console on the Pi | **An HDMI screen is required, and serial stays too.** Input comes from a **USB keyboard**, and a **USB mouse** moves a pointer. Both are in this milestone, split into PRDs 0009 (HDMI console) and 0010 (USB keyboard and mouse). | 2026-12-13 |
| D6 | M6 budgets | **Kernel image ≤ 64 KiB, EFI loader ≤ 4 KiB, ≤ 5,500 code lines**, for all of M6 (0008–0010). The first answer was 32 KiB / 3,000 lines, given for HDMI only; it was raised once USB input joined the scope. | 2026-12-13 |
| D7 | Milestone name and PRD split | **"M6: Stick, Screen and USB"**: one milestone, three PRDs (0008 stick image, 0009 HDMI console, 0010 USB keyboard and mouse), implemented and merged in that order. | 2026-12-13 |
| D8 | Parallels in M6, and the loader's budget | **The screen (0009 D5) and the keyboard and mouse (0010 D5) also come to Parallels in M6.** The EFI loader's budget rises from 4 KiB to **6 KiB**, for the GOP query, the MCFG lookup and the boot info record. Kernel and line budgets stay as in D6. | 2026-12-13 |

## Open questions

None. The draft's Q1–Q6 became D2–D7.

## Verification tasks

- [ ] V1: A Pi 4B with an up-to-date EEPROM boots our image from a USB 2 stick and a USB 3
  stick, in both a blue USB 3 port and a black USB 2 port.
- [ ] V2: Which EEPROM release first booted USB by default, and how a learner checks theirs
  (`vcgencmd bootloader_version` needs Raspberry Pi OS; without it, the Imager's "USB Boot"
  image updates it regardless).
- [ ] V3: The Pi bootloader accepts our FAT32 layout (1 sector per cluster, 32 reserved
  sectors). If it doesn't, try 4 KiB clusters.
- [ ] V4: `status=progress` on the macOS `dd` versions we support. Which `diskutil info -plist`
  keys mark an external, removable disk (`Internal`, `Removable`, `Ejectable`,
  `RemovableMediaOrExternalDevice`) on current macOS.
- [ ] V5: balenaEtcher and Raspberry Pi Imager both take our `.img` and `.img.zip`
  without warnings (Etcher warns about images without a partition table, so check it
  recognizes ours).

## References

- Raspberry Pi documentation, "Raspberry Pi boot EEPROM" and "USB mass storage boot":
  BOOT_ORDER, its default value, FAT16/FAT32 on MBR.
- Raspberry Pi documentation, "Boot folder contents": `start4.elf`, `fixup4.dat`, the
  device tree file, `config.txt`.
- Microsoft, "FAT32 File System Specification" (fatgen103): the BPB, FSInfo, cluster-count
  rules, and long file name entries.
- balenaEtcher (<https://etcher.balena.io>) and Raspberry Pi Imager
  (<https://www.raspberrypi.com/software/>): supported image formats.
- `man dd`, `man diskutil` (macOS).

## Changelog

- 2026-12-13: Initial draft.
- 2026-12-13: Q&A: decided D2–D7. Screen and USB input moved to 0009 and 0010.
- 2026-12-13: Implemented (image, `make usb`, CI checks); see the implementation notes.
- 2026-12-13: D8: the screen and USB input also come to Parallels in M6; loader budget 6 KiB.
