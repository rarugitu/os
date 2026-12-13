# 0007 — Running under Parallels Desktop

- Status: Implemented (M5); verified on Parallels Desktop Standard on an M5 Mac (2026-12-13)
- Owner: @rarugitu
- Milestone: M5 (Parallels)
- Last updated: 2026-12-13

## Summary

Make Heniek run in a **Parallels Desktop** virtual machine on an Apple Silicon Mac. After a
one-time, five-minute VM setup in the Parallels window, one command does the rest:
`make parallels` rebuilds the boot image, starts the VM, and connects your terminal to
Heniek's serial console. This works with **Parallels Desktop Standard**, which has no
command-line tool (D5). With Pro or Business, `prlctl` can also automate the one-time setup.

A Parallels VM isn't like QEMU's `virt` machine or a Raspberry Pi. It has no way to load a
kernel directly. It starts **UEFI firmware**, which boots an **EFI application** from a
disk, and describes the hardware in **ACPI tables** instead of a device tree. So M5 adds a
small **EFI loader**: a UEFI program that carries the normal kernel inside it, copies it to
its load address, says goodbye to the firmware, and jumps to it. The kernel then sees the
same thing as on every other board: it starts at its link address with the MMU off. Only the
loader, a new `board/parallels.*`, the Makefile and a host-side helper script are new.

That keeps the kernel unchanged, and adds a teaching chapter: how a modern PC-style
machine boots (UEFI, PE/COFF files, boot services, ACPI) compared with the "load a blob
at an address" style of QEMU and the Pi.

## Goals

- **One command on a Mac:** after the one-time VM setup, `make parallels` goes from a
  code change to the `>` prompt in your terminal.
- Works with **Parallels Desktop Standard** (no `prlctl`). Pro/Business only add extras.
- Every shell command and every `fault KIND` works in the VM. `poweroff` stops the VM and
  `reboot` restarts it.
- The kernel itself doesn't change: only a new board, the EFI loader and build/host tooling.
- The EFI loader is tested in CI, under QEMU with standard UEFI firmware (edk2), because
  CI can't run Parallels.

## Non-goals

- A console in the Parallels **window** (framebuffer text plus a USB keyboard driver). Input
  and output stay on the serial port; the window only shows a short "connect here" message.
  A screen console could be a later PRD. *(Update: it's now part of M6, in PRDs 0009 and
  0010.)*
- Reading ACPI tables **in the kernel**, or interpreting AML. Board facts stay compile-time
  constants in `board/parallels.h`, as on the other boards (the loader only *checks* them).
- Disks, network, USB, virtio, multiple cores, interrupts.
- Other Mac hypervisors (VMware Fusion, UTM's "Apple Virtualization" mode) and Intel Macs.
- Secure Boot signing.

## What a Parallels VM looks like

Parallels doesn't document its virtual ARM hardware. These facts were **reported by two
hobby-OS projects** that boot on Parallels (see *References*) and must be confirmed on our
own VM first (V1). Heniek's design must not rely on anything else.

| Item | Reported value | Notes |
|------|----------------|-------|
| Firmware | UEFI with ACPI, OEM ID `PRLS` | No device tree, and no direct kernel loading. |
| Serial console | PL011 UART at `0x0211_0000` | The same UART as QEMU `virt` and the Pi. Listed in the ACPI **DBG2** table; there's **no SPCR** table. Polled input works. |
| Interrupt controller | GICv3: distributor `0x0201_0000`, redistributors `0x0250_0000` | Not needed until an interrupts PRD. |
| PSCI conduit | `smc` (from the ACPI FADT) | For `poweroff` and `reboot`. |
| Timer | Generic timer, PPIs 30 and 27 | Heniek only reads the counter. |
| Exception level at boot | EL1 expected on M1/M2 Macs | Possibly EL2 on newer Macs with nested virtualization (V5). `boot.S` already handles both. |
| RAM base | `0x4000_0000` (1 GiB), as on QEMU `virt` | Inferred from CosmoOS's report that a 4096 MB VM's "RAM ends at 5120 MiB". So the Parallels board uses the same `KERNEL_BASE` and `USER_BASE` as `qemu-virt`. |
| Host side of the serial port | A Unix socket or an output file | Set in the VM's *Configure → Hardware → Add → Serial Port* dialog, or with `prlctl set <vm> --device-add serial --socket <path>` on Pro/Business. |
| Pitfalls reported | An `isb` is needed after page-table updates on Apple CPUs; wide or unaligned reads of device memory fault; device addresses changed in Parallels 27.1 | Heniek already uses `isb` after enabling the MMU and only does aligned 32-bit MMIO. |

## Design overview

```
make parallels
  │
  ├─ build kernel.bin for BOARD=parallels           (the normal kernel, unchanged)
  ├─ build BOOTAA64.EFI = EFI loader + kernel.bin    (efi/, .incbin as for user.bin)
  ├─ rebuild the boot image with \EFI\BOOT\BOOTAA64.EFI, in place, at a fixed path
  │  that the VM was pointed at during the one-time setup (the default path UEFI boots)
  └─ tools/parallels.py: start the VM (open its .pvm bundle), wait for the serial
     socket, and connect your terminal to it

Inside the VM:
  UEFI firmware ──▶ EFI loader (EL1 or EL2, MMU on, firmware still in charge)
                      1. print "Heniek is starting on the serial port..." on the VM screen
                      2. check the board constants against ACPI DBG2 (UART address)
                      3. reserve the kernel and user blocks (AllocatePages at fixed address)
                      4. copy kernel.bin to KERNEL_BASE
                      5. ExitBootServices: from now on the firmware is gone
                      6. clean caches, turn the MMU and caches off, jump to KERNEL_BASE
                   ──▶ cpu/boot.S, exactly as on QEMU and the Pi
```

Nested images, like a set of Russian dolls: `BOOTAA64.EFI` contains `kernel.bin`, which
contains `user.bin`.

## Requirements

### Board

| ID | Pri | Requirement |
|----|-----|-------------|
| PRL-1 | P0 | `BOARD=parallels` builds a kernel whose board layer is `board/parallels.h` / `.c`: UART base (PL011), UART clock, a 2 MiB device block covering the UART, and RAM layout. No other kernel file changes, except moving shared PSCI code into one place if both PSCI boards need it (see the technical notes). |
| PRL-2 | P0 | `poweroff` and `reboot` use PSCI `SYSTEM_OFF` / `SYSTEM_RESET` through the conduit Parallels uses (`smc` reported; V6). `poweroff` must stop the VM, and `reboot` must show the banner again. |
| PRL-3 | P0 | `KERNEL_BASE` and `USER_BASE` sit in RAM that the firmware reports as free (V2). The 0005 linker checks (2 MiB alignment, user block above the kernel block) still apply. |

### EFI loader

| ID | Pri | Requirement |
|----|-----|-------------|
| EFI-1 | P0 | A new top-level folder `efi/` (with a README, per 0006) holds the loader. Its output is `build/parallels/BOOTAA64.EFI`, a valid PE/COFF EFI application for AArch64 that embeds `kernel.bin` with `.incbin`. |
| EFI-2 | P0 | The loader builds with **both toolchains** (0003 BLD-1). Unless Q1 decides otherwise, the PE/COFF header is written by hand in assembly, as Linux does for its arm64 `Image`, and the file is produced with `objcopy -O binary`. |
| EFI-3 | P0 | Before leaving the firmware, the loader prints one short message on the firmware console (the VM window), telling the user that Heniek runs on the serial port and how to connect. |
| EFI-4 | P0 | The loader reserves the kernel's and the user's 2 MiB blocks with `AllocatePages(AllocateAddress, ...)`. If that fails, it prints which address range was unavailable and returns to the firmware. It must never overwrite memory it doesn't own. |
| EFI-5 | P0 | It calls `GetMemoryMap` then `ExitBootServices`, retrying if the memory map changed in between (the UEFI-specified pattern). |
| EFI-6 | P0 | The hand-off: clean the data cache for the kernel image to the Point of Coherency, invalidate the instruction cache, turn the MMU and caches off at the **current** EL (EL1 or EL2), and branch to `KERNEL_BASE` with interrupts masked. The kernel then starts exactly as on the other boards. |
| EFI-7 | P1 | The loader checks the UART address in the ACPI **DBG2** table against `BOARD_UART_BASE`. On a mismatch, it prints both values on the VM screen and stops, instead of booting a kernel that would print nothing ("Fail loudly", 0000). |
| EFI-8 | P2 | `make parallels LOADER_DEBUG=1` prints the UEFI memory map and the ACPI table list on the VM screen, to make V1 and V2 (and future Parallels updates) easy to check. |
| EFI-9 | P0 | The loader stays small and readable: it uses only the handful of UEFI services above, and defines the few UEFI structures it needs itself (no EDK2 or gnu-efi headers). |

### Host tooling

| ID | Pri | Requirement |
|----|-----|-------------|
| HOST-1 | P0 | **One-time setup, Parallels Standard:** `docs/parallels.md` walks through creating the VM in the Parallels window, with screenshots or exact menu names: "Other OS", boot from `build/parallels/<boot image>`, about 256 MiB of RAM, 1 CPU, no network, and a serial port backed by the socket `build/parallels/serial.sock`. `make parallels-setup` prints the same steps with the real paths filled in. |
| HOST-2 | P0 | **Every run:** `make parallels` (macOS only) builds the loader, rewrites the boot image **in place** at the same path, then runs `tools/parallels.py`, which starts the VM if it isn't running (by opening its `.pvm` bundle, V8), waits for the serial socket, and connects the terminal to it. Ctrl-] disconnects; the VM keeps running. Heniek's own `poweroff` and `reboot` stop and restart the VM. |
| HOST-3 | P0 | The boot image is built with tools that ship with macOS or the Python standard library (V3). The only extra requirement is Parallels Desktop itself, any edition. `tools/parallels.py` uses only the Python standard library to talk to the socket (no `socat`). |
| HOST-4 | P1 | **Pro/Business extra:** if `prlctl` is installed, `make parallels-setup` does the one-time setup itself (create the VM, attach the image and the serial socket), and `make parallels-stop` / `make parallels-delete` work. Without `prlctl` these targets explain what to do by hand. |
| HOST-5 | P1 | `make test BOARD=parallels` runs the board-neutral test cases (`boot_el2.txt` or `boot.txt` depending on V5, `isolation.txt`, `reboot.txt`, the crash cases) against the VM, using `tools/parallels.py --stdio` as the runner's `--cmd`. It's run by hand on a Mac, not in CI. Crash cases need a test kernel in the boot image, so the script swaps images between cases. |
| HOST-6 | P2 | `docs/mac.md` explains the ways to run Heniek on a Mac: Parallels (`make parallels`), QEMU from Homebrew (`make run`), and UTM. |

### Testing in CI

| ID | Pri | Requirement |
|----|-----|-------------|
| TST-10 | P1 | CI boots the EFI loader under QEMU `virt` with edk2 firmware (Debian/Ubuntu package `qemu-efi-aarch64`), booting the same ISO as Parallels from a virtual CD drive. It carries the unchanged `qemu-virt` kernel, whose load address edk2 leaves free (V7). The boot, isolation and poweroff cases must pass. This tests the UEFI path on every push, even though CI can't run Parallels. |

## Acceptance criteria

1. On an Apple Silicon Mac with **Parallels Desktop Standard**: after following the one-time
   setup guide, `make parallels` shows the Heniek banner and the `>` prompt in the terminal
   within 15 s. After changing code, running `make parallels` again boots the new build,
   with no clicks in the Parallels UI.
2. Every command from 0002 and 0005 works in the VM. Every `fault KIND` restarts the shell
   without a kernel panic. `poweroff` stops the VM; `reboot` brings the banner back.
3. The VM window shows the loader's "connect on the serial port" message.
4. `make test` for `qemu-virt` and `rpi4` is unchanged and passes; the M5 budgets hold.
5. CI runs the EFI loader under QEMU + edk2 (TST-10) on every push.

## Technical notes

- **Why a loader, and not an EFI kernel?** Turning the kernel itself into an EFI application
  would mean making it relocatable (UEFI loads applications at any address), which touches
  every board. A loader keeps the kernel's contract ("start at `KERNEL_BASE`, MMU off") the
  same everywhere, and keeps all UEFI code in one folder.
- **UEFI leaves the MMU on.** The firmware runs with its own identity-mapped page tables and
  caches on. The loader's copy of `kernel.bin` may still be sitting in the data cache, so it
  must be cleaned to memory *before* the MMU and caches are switched off (EFI-6). This is
  the same lesson as 0005 MMU-8, from the other side.
- **The firmware's EL.** UEFI starts applications at EL1 or EL2, whichever it runs at, so
  the hand-off writes `SCTLR_EL1` or `SCTLR_EL2` depending on `CurrentEL`. `cpu/boot.S`
  already drops from EL2 to EL1.
- **PSCI is shared.** `qemu-virt` and `parallels` both power off through PSCI. The `smc`/`hvc`
  code in `board/qemu-virt.c` moves to a shared `board/psci.c`, with the conduit chosen by
  a board constant. That's the one change to an existing board file.
- **Device memory.** The UART at `0x0211_0000` lies in the 2 MiB block from `0x0200_0000`,
  which also holds the GIC distributor. One device block is enough for M5.
- **The UART clock.** A virtual PL011 ignores the baud-rate divisor, so `BOARD_UART_CLOCK`
  only needs a plausible value (24 MHz, as on QEMU).
- **Parallels updates.** Parallels has changed its virtual hardware between releases
  (27.1, see *References*). EFI-7 and EFI-8 exist so that such a change shows up as a clear
  message on the VM screen, not a silent black terminal.

## Implementation notes (M5)

- **Tested under QEMU + edk2:** the ISO boots from a virtual CD with the firmware at EL1
  (`tests/efi.txt`) and at EL2 (`boot_el2.txt`), on both toolchains. The DBG2 check
  passes there (QEMU's UART at `0x0900_0000`), and a Parallels build booted under QEMU
  stops with the mismatch message, as EFI-7 requires.
- **Boot medium (D6):** the ISO (`build/parallels/heniek.iso`), because Parallels' "new VM
  from an image file" wizard takes it directly. `tools/make_boot_image.py` writes it (and a
  FAT image, `esp.img`) with the Python standard library, so V3's "no extra installs" holds.
  Whether Parallels picks up an ISO rewritten in place (V3a) is still to check.
- **Hand-off:** the loader cleans its own image to memory, cleans and invalidates the
  kernel and user blocks, turns the MMU and caches off at the current EL, invalidates the
  blocks again (lines fetched speculatively), then jumps. QEMU doesn't model caches, so
  only a real Parallels VM can confirm this: it worked there (V6, first boot and reboots).
- **Size:** the loader is 3.9 KiB without the kernel, about 1.5 KiB of which is
  `lib/printf.c`. That leaves little room under the 4 KiB budget (D4).
- **Not done:** HOST-4 (`prlctl` automation for Pro/Business) can't be tested without
  those editions, so `make parallels-setup` only prints the steps. EFI-8's debug mode at first
  listed only free memory; M6 added `efi/probe.c`, which lists the ACPI tables, screen
  modes, PCI devices and USB ports too. `make test BOARD=parallels` runs only the boot
  and isolation cases (HOST-5), and was tested against a fake serial socket, not a real VM.
- **`board/psci.c`:** the PSCI code from `board/qemu-virt.c` is now shared with Parallels.
  Each board header picks the conduit with `BOARD_PSCI_USES_SMC`.

## Alternatives considered

| Option | Effort | Why not (or not only) |
|--------|--------|------------------------|
| **QEMU from Homebrew** (`brew install qemu`, `make run`) | None: works today | Already possible; it doesn't use Parallels. Documented by HOST-6. |
| **UTM** (a free Mac app built on QEMU, with a CLI) | Docs only | It can boot `kernel.elf` on a QEMU `virt` machine directly, with no kernel changes. A good option to document (HOST-6), but it isn't Parallels and teaches nothing about UEFI (D5). |
| **Generate the `.pvm` bundle ourselves** | Medium | Would remove the one-time setup even on Standard, but relies on Parallels' undocumented `config.pvs` format, which can break with any update (D5). |
| **Make the kernel itself an EFI application** | High | It needs a relocatable kernel; see the technical notes. |
| **Chain-load with GRUB** | Medium | GRUB can load a raw image, but it's a large external dependency to build and explain. |
| **Parse ACPI in the kernel** | High (~300+ lines) | More robust across Parallels versions, but against "board facts are constants". The loader's DBG2 check (EFI-7) catches changes cheaply. |

## Decisions

| # | Question | Decision | Date |
|---|----------|----------|------|
| D1 | Which Mac virtualizer is the M5 target? | **Parallels Desktop**, at the owner's request. QEMU and UTM are documented as alternatives. | 2026-12-13 |
| D2 | How does Heniek get control in a UEFI VM? | **A separate EFI loader that embeds the unchanged kernel**, rather than an EFI-capable kernel. | 2026-12-13 |
| D3 | How is the PE/COFF file made? | **A hand-written header in assembly** plus `objcopy -O binary`, like Linux's arm64 `Image`. It works with both toolchains (EFI-2) and shows that "an EFI app is just a file with this header". | 2026-12-13 |
| D4 | M5 budgets | **The kernel image stays at ≤ 24 KiB; the loader, excluding the embedded kernel, ≤ 4 KiB; ≤ 2,400 code lines in total.** | 2026-12-13 |
| D5 | Parallels edition, and VM setup without `prlctl` | **Target Parallels Desktop Standard**, which has no command-line tool (the CLI is a Pro/Business feature). The VM is created **once by hand**, following a guide (HOST-1). After that, `make parallels` automates every run (HOST-2). `prlctl` automation is an optional extra (HOST-4). Writing `.pvm` bundles ourselves and switching to UTM were rejected. | 2026-12-13 |
| D6 | Boot medium: a hard-disk image or an ISO? | **Decided by V3:** whichever one Parallels boots from the default path *and* `make` can build on macOS without extra installs. | 2026-12-13 |
| D7 | Milestone name | **M5: Parallels.** | 2026-12-13 |

## Open questions

None at the moment.

## Verification tasks

Results from the first real run (2026-12-13, Parallels Desktop Standard on an M5 Mac):
the ISO booted, the loader handed over, and the shell worked over the socket serial port.
`info` showed `MIDR_EL1 410f0000`: Parallels reports a generic Arm CPU (implementer
`0x41`, part `0x000`), not the Apple core.

- [x] V1: The PL011 at `0x0211_0000` works, and the DBG2 table reports the same address
  (the loader's check passed). PSCI via `smc` works (V6). Unlike the reports we started from, Parallels **does**
  publish an SPCR table: the probe lists `FACP DBG2 GTDT MCFG PCCT SPCR APIC PPTT`.
- [x] V2: RAM starts at `0x4000_0000`, and `AllocateAddress` got
  `0x4008_0000–0x403F_FFFF`, so `KERNEL_BASE` and `USER_BASE` are the same as on QEMU `virt`.
- [x] V3: The ISO (`heniek.iso`, El Torito EFI entry) boots from Parallels' "install
  from an image file" wizard. It's built by `tools/make_boot_image.py` with no extra installs.
- [ ] V3a: Does Parallels re-read a boot image that changed in place while the VM was off,
  or does it cache it? If it caches it, `make parallels` must reattach the image some other way.
- [x] V4: Yes: in Parallels Standard, an ARM VM can have a **socket**-backed serial port
  (`/tmp/heniek-serial.sock`, mode Server), and `make parallels` connects to it both ways.
  It boots EFI as created by the wizard. Still open: the `prlctl` options for
  Pro/Business (HOST-4).
- [x] V5: On an **M5** Mac, the loader starts at **EL1**: the banner has no "started at
  EL2" line. Not yet tried on M1–M4 Macs. The loader and kernel handle both levels.
- [x] V6: Yes: `poweroff` (PSCI `SYSTEM_OFF`) switches the VM off, and `reboot`
  (`SYSTEM_RESET`) restarts it through the firmware and the loader, back to the banner.
- [ ] V8: Does `open <vm>.pvm` (or `open -a "Parallels Desktop" <vm>.pvm`) start a stopped
  VM on Standard, so `make parallels` can boot it without a click? If not, `make parallels`
  asks the user to press Start and waits for the socket.
- [x] V7: Under QEMU + edk2 the loader can reserve `0x4008_0000–0x403F_FFFF` with
  `AllocateAddress`, so `make test` runs the unchanged qemu-virt kernel through the loader.

## References

- Third-party reports of Parallels' virtual hardware (unofficial, to be verified):
  [CosmoOS #376](https://github.com/vkuttyp/CosmoOS/pull/376) (DBG2/PL011 address,
  GICv3, PSCI via SMC, no SPCR, the ISB pitfall) and
  [Ouroboros #407](https://github.com/hansolovkarlsson/Ouroboros/pull/407) (Parallels 27.1
  device changes, serial output file).
- Parallels Desktop editions: the command-line interface (`prlctl`) is listed only for Pro
  and Business ([Parallels: buy page](https://www.parallels.com/products/desktop/buy/index-2.html),
  [developer guide: CLI utility](https://docs.parallels.com/parallels-desktop-developers-guide/command-line-interface-utility)).
- Parallels Desktop command-line reference: `prlctl ... --device-add serial
  {--output <file> | --socket <name>}` (Parallels developer guide, "Virtual serial port").
- UEFI Specification 2.10: §2.1.1 (the removable-media boot path
  `\EFI\BOOT\BOOTAA64.EFI`), §7.2 (`AllocatePages`), §7.4 (`ExitBootServices`).
- Linux `arch/arm64/kernel/head.S` and `efi-header.S`: a hand-written PE/COFF header on an
  AArch64 image.

## Changelog

- 2026-12-13: Initial draft.
- 2026-12-13: Verified on a real VM (Parallels Desktop Standard, M5 Mac): V1–V6 done; V3a, V8 and the M1–M4 part of V5 still open.
- 2026-12-13: Implemented in M5 and tested under QEMU + edk2; see the implementation notes.
- 2026-12-13: Decided D3–D7: a hand-written PE/COFF header, the budgets, Parallels Standard
  with a one-time manual setup, boot medium chosen by V3, and the name "M5: Parallels".
  Reworked the host tooling (HOST-1 to HOST-5) for an edition without `prlctl`.
