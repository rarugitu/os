# tools/ — helper scripts for the build

These are small Python 3 scripts (standard library only) that the `Makefile`
runs for you. They aren't part of the kernel, so they don't count towards the
line budget.

| Script | Run by | What it does |
|--------|--------|--------------|
| `count_lines.py` | `make loc` | Counts **code lines** (not blank, not only a comment) in Rust files (assembly in `global_asm!` included) and linker scripts, prints a table per directory and the comment-to-code ratio, and fails if the total is over the milestone budget (PRD 0006). |
| `fetch_firmware.py` | `make sdcard` / `make image BOARD=rpi4` | Downloads the Raspberry Pi firmware from the release pinned in `board/rpi4-firmware.sha256`, checks every file's SHA-256, and copies the files into the SD-card folder (PRD 0004 RPI-5a). Downloads are cached in `build/firmware-cache/`. |
| `make_boot_image.py` | `make efi`, `make parallels` | Puts `BOOTAA64.EFI` on a FAT image and an EFI-bootable ISO, using only the standard library (PRD 0007). |
| `make_disk_image.py` | `make image BOARD=rpi4` | Turns the Pi's boot files into a ready-to-write disk image: an MBR partition table plus a FAT32 file system with long file names, byte-for-byte reproducible (PRD 0008). |
| `write_image.py` | `make usb DISK=...` | Writes that image to a USB stick after checking it's an external, removable disk that isn't the system disk, and asking you to confirm (PRD 0008 WR-2 to WR-5). |
| `parallels.py` | `make parallels`, `make parallels-setup` | Prints the one-time Parallels VM setup, starts the VM, and connects your terminal (or the test runner) to its serial socket. |
| `screen_text.py` | `make test` (`? REGEX` steps) | Turns a QEMU screenshot of Heniek's screen back into text, cell by cell, by exact match against `lib/font.rs` (PRD 0009 TST-15). |
| `make_font.py` | by hand | Converts the Spleen 8×16 BDF font into `lib/font.rs`. Only needed to change the font. |
| `check_headers.py` | `make lint` | Checks the rules from PRD 0006: every source file starts with a header comment (COM-1), no unnamed hex constants: name them with `const` (COM-4), no files nested too deeply (LAY-1), and a `README.md` in every code directory (LAY-2). |

Run them by hand from the repository root:

    python3 tools/count_lines.py --max 1000 cpu board drivers kernel lib user linker.ld
    python3 tools/check_headers.py

Each problem is printed as `file:line: message`, so most editors can jump
straight to it. Both scripts exit with status 0 on success and 1 on failure.
