# efi/ — the EFI loader: how UEFI firmware starts Heniek

QEMU and the Raspberry Pi load the kernel straight to its address. Machines with
**UEFI firmware**, like a Parallels Desktop VM, work differently: the firmware runs an
*EFI application* from a disk (`\EFI\BOOT\BOOTAA64.EFI`) and stays in charge until that
application says it's done. This folder is that application. It carries the normal
kernel inside it, copies it into place, says goodbye to the firmware, and jumps to it,
so the kernel starts exactly as on every other board (PRD 0007). On the way, it asks the
firmware for the screen (GOP) and leaves what it found in a boot info record (PRD 0009).

| File | What it does |
|------|--------------|
| `loader.c` | **Start here.** The loader's steps, from saying hello to jumping into the kernel. |
| `header.S` | The PE/COFF header, written by hand, that makes the file an EFI application. |
| `efi.ld` | Its memory layout: header, code, data, each on a 4 KiB boundary. |
| `handoff.S` | Turning the MMU and caches off safely, then jumping to the kernel. |
| `kernel_image.S` | Embeds `kernel.bin` with `.incbin`, like `kernel/user_image.S` embeds the shell. |
| `efi.h` | The few UEFI structures the loader uses, defined by hand. |
| `boot_info.h` | The boot info record the loader leaves below the kernel (the screen's framebuffer, PCIe), shared with `kernel/boot_info.c`. |
| `loader.h` | The helpers `loader.c` shares with `probe.c` (printing, reading ACPI tables). |
| `probe.c` | Debug builds only (`LOADER_DEBUG=1`): a report of the ACPI tables, screen modes, PCI devices and USB ports. |

How it's built: `make efi` makes `build/<board>/BOOTAA64.EFI`, then
`tools/make_boot_image.py` puts it on a FAT image and a bootable ISO
(`build/<board>/heniek.iso`). `make test` boots that ISO under QEMU with edk2 UEFI
firmware, so the loader is tested even without Parallels.
