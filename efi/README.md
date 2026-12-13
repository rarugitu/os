# efi/ — the EFI loader: how UEFI firmware starts Heniek

QEMU and the Raspberry Pi load the kernel straight to its address. Machines with
**UEFI firmware**, like a Parallels Desktop VM, work differently: the firmware runs an
*EFI application* from a disk (`\EFI\BOOT\BOOTAA64.EFI`) and stays in charge until that
application says it's done. This folder is that application. It carries the normal
kernel inside it, copies it into place, says goodbye to the firmware, and jumps to it,
so the kernel starts exactly as on every other board (PRD 0007). On the way, it asks the
firmware for the screen (GOP), PCIe and the interrupt controller (ACPI), and leaves what
it found in a boot info record (PRD 0009).

| File | What it does |
|------|--------------|
| `loader.rs` | **Start here.** The loader's steps, from saying hello to jumping into the kernel. Embeds `kernel.bin` with `include_bytes!`, like `kernel/user_loader.rs` embeds the shell. |
| `efi.rs` | The few UEFI structures the loader uses, defined by hand. |
| `handoff.rs` | Turning the MMU and caches off safely, then jumping to the kernel (assembly). |
| `boot_info.rs` | The boot info record the loader leaves below the kernel (the screen's framebuffer, PCIe, the GIC), shared with `kernel/boot_info.rs`. |
| `probe.rs` | Debug builds only (`LOADER_DEBUG=1`): a report of the ACPI tables, screen modes, PCI devices and USB ports. |
| `boot_info.h` | The C version of `boot_info.rs`, kept while the kernel's C files are still here for reference. |

How it's built: `make efi` runs `rustc --target aarch64-unknown-uefi` on `loader.rs`.
For that target the compiler and its linker (`lld-link`) write the PE/COFF file UEFI
runs, header included, as `build/<board>/BOOTAA64.EFI`. Then `tools/make_boot_image.py`
puts it on a FAT image and a bootable ISO (`build/<board>/heniek.iso`). `make test`
boots that ISO under QEMU with edk2 UEFI firmware, so the loader is tested even without
Parallels.
