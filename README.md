# Heniek

**A tiny operating system for AArch64, written from scratch to be read and learned from.**

Heniek is a minimal OS in Rust (`no_std`, no crates) and a little ARM assembly. It boots on
QEMU's `virt` machine (and later on a Raspberry Pi 4B), talks to you over a serial
console, and runs a small interactive shell. Along the way it shows the core ideas
of an operating system, from the first instruction after power-on to a protected
user-mode program that makes system calls, in a codebase you can read in one sitting.

> **Status:** milestones M1–M5 are implemented, and M6 is under way: the USB stick
> image (PRD 0008) and the screen console (0009: HDMI on the Pi, the window in
> Parallels) are done, and so is the USB keyboard and mouse (0010) for Parallels and
> QEMU, hubs included, and on a real Pi 4. Heniek boots on QEMU, turns on the MMU, and runs its shell as an
> unprivileged user program that reaches the kernel only through system calls. The same
> code builds for the Raspberry Pi 4 (from a USB stick or SD card) and for a Parallels
> Desktop VM (started by UEFI through a small EFI loader), where it has been run on an
> M5 Mac, console window included. M7 is implemented too: the CPU sleeps while waiting
> (GICv2 on QEMU and the Pi, GICv3 in Parallels) and Ctrl+C stops a looping program.
> In Parallels it went from 100% to about 22% of a core, and a real Pi 4 sleeps 96% of the
> time. Still to do: checks on a real Pi for M4 and M6; they pass their tests under QEMU.
> Since M7, Heniek is written in Rust instead of C (PRD 0012): the same design, the same
> output, every test unchanged.

## Why Heniek?

Most real kernels are too big to read, and most toy kernels skip the interesting
parts. Heniek aims for the middle: **small enough to understand completely, real
enough to teach how an OS works.**

- **Educational first.** Every file opens with a gentle explanation of what it does
  and why. Assembly is commented line by line, and every register bit gets a name.
  When smaller and easier to understand conflict, easier wins.
- **Tiny by design.** The whole image is at most 24 KiB, and the code is at most 2,000 lines
  (comments are free and don't count). Size limits are checked automatically, so every
  feature has to earn its place.
- **No hidden code.** There's no libc, no Rust crates, no bootloader framework and no
  third-party runtime: only Rust's `core` library, which needs nothing but a CPU. Every
  instruction that runs is in this repository (plus the Pi's firmware on real hardware).
- **Real concepts.** Exception levels, a vector table, an MMU with page tables,
  kernel/user isolation and system calls: small, but done properly.

## What it will look like

```
Heniek 1a2b3c4 (EL1, timer 62500000 Hz)
MMU on
Type 'help' for commands.
> help
help             list commands
echo ARGS...     print arguments
uptime           seconds since boot
info             CPU and system info
peek ADDR [N]    hexdump N bytes (default 64) at ADDR
fault KIND       deliberately break the rules (to watch isolation work)
reboot           reset the machine
poweroff         power off the machine
> fault kread
[user fault: EC=0x24 FAR=0x40080000 ELR=0x40201234]
>
```

In that last step the shell tries to read kernel memory. The hardware stops it, the kernel
reports the fault and restarts the shell, and the system keeps running. That's kernel/user
separation in one command.

## The journey: milestones

Each milestone is a self-contained step, tagged in git so you can check out any stage
and compare it with the next.

| Milestone | What you get | What you learn |
|-----------|--------------|----------------|
| **M1: Hello** | Boots on QEMU and prints a banner over serial. Every crash prints a readable dump. | How an ARM CPU starts, exception levels, the stack and `.bss`, a UART driver, exception vectors |
| **M2: Shell** | An interactive shell with line editing and built-in commands | Polled I/O, parsing, a command table, reading system registers (timer, CPU ID) |
| **M3: Isolation** | The MMU is on, and the shell runs as an unprivileged user program that talks to the kernel through system calls | Page tables, memory protection, EL0 vs EL1, `svc`/`eret`, checking user pointers |
| **M4: Metal** | The same OS boots on a real Raspberry Pi 4B | Board abstraction, real hardware clocks and caches, SD-card boot |
| **M5: Parallels** | After a one-time setup, one command boots Heniek in a Parallels Desktop VM on a Mac | UEFI firmware, EFI applications (PE/COFF), boot services, ACPI tables |
| **M6: Stick, Screen and USB** *(in progress)* | Boot a Pi 4 from a USB stick (written with Etcher, Raspberry Pi Imager, or one command on a Mac) and use it with an HDMI screen, a USB keyboard and a mouse; the same screen, keyboard and mouse in the Parallels window | Partition tables and FAT; mailboxes and framebuffers; PCIe, xHCI rings, USB descriptors and hubs, HID reports |
| **M7: Interrupts** | The CPU sleeps while Heniek waits for a key (about 5% of a core instead of 100%), and Ctrl+C stops a program stuck in a loop | The generic timer, interrupt controllers (GICv2, GICv3, ACPI's MADT), `wfi`, the IRQ vector, a tick |

## Design at a glance

| | |
|---|---|
| Architecture | AArch64 (ARMv8-A), single core |
| Targets | QEMU `virt` (Cortex-A72), then Raspberry Pi 4B |
| Language | Rust 2024 (`#![no_std]`), with AArch64 assembly in `global_asm!` where the CPU needs it |
| Toolchain | `rustc` alone (no Cargo), pinned in `rust-toolchain.toml`; LLVM's `llvm-objcopy` |
| Console | PL011 UART and USB keyboards, polled every 1 ms; the CPU sleeps in between (M7) |
| Memory | MMU off in M1–M2; identity-mapped with kernel/user protection from M3 |
| Tests | Python script that boots QEMU headless and drives the shell, run in CI on every PR |

Deliberately **not** included: multitasking, filesystems, networking, graphics, USB,
multi-core. Each could be a future chapter.

## Repository layout

The folders are deliberately shallow (one level deep), so nothing is hard to find:

```
cpu/       code that talks directly to the CPU: boot, exceptions, MMU, user mode
board/     everything that differs between machines: QEMU, Raspberry Pi, Parallels
drivers/   device drivers: the UART, the screen, the GIC, USB keyboards and mice
kernel/    the kernel's own logic: startup order, system calls, loading the shell
lib/       small helpers for the kernel (global variables, device registers, the font)
user/      the shell, which runs as a user program
efi/       the EFI loader: how UEFI firmware (e.g. in Parallels) starts Heniek
tests/     automated boot and shell tests
tools/     helper scripts
docs/      guided tour and diagrams
prd/       product requirements: the design behind all of the above
```

## Reading order

New to the code? Read these files in this order. The guided tour in
[`docs/tour.md`](docs/tour.md) tells the same story in prose.

1. [`linker.ld`](linker.ld): where everything goes in memory
2. [`cpu/boot.rs`](cpu/boot.rs): the first instructions after power-on
3. [`kernel/main.rs`](kernel/main.rs): the kernel's list of modules, and `kmain()`, the first Rust function
4. [`board/mod.rs`](board/mod.rs) and [`board/qemu_virt.rs`](board/qemu_virt.rs): what differs per machine
5. [`drivers/uart.rs`](drivers/uart.rs): the serial port
6. [`kernel/console.rs`](kernel/console.rs) and [`lib/global.rs`](lib/global.rs): printing, and the kernel's global variables
7. [`cpu/vectors.rs`](cpu/vectors.rs) and [`cpu/exceptions.rs`](cpu/exceptions.rs): what happens when things go wrong
8. [`cpu/mmu.rs`](cpu/mmu.rs): page tables, and who may touch which memory
9. [`kernel/user_loader.rs`](kernel/user_loader.rs) and [`cpu/usermode.rs`](cpu/usermode.rs): starting the shell at EL0
10. [`user/shell.rs`](user/shell.rs) and [`user/commands.rs`](user/commands.rs): the shell
11. [`user/syscalls.rs`](user/syscalls.rs), [`kernel/syscall.rs`](kernel/syscall.rs) and [`kernel/uaccess.rs`](kernel/uaccess.rs): system calls, from both sides
12. [`efi/loader.rs`](efi/loader.rs) and [`efi/handoff.rs`](efi/handoff.rs): starting Heniek from UEFI firmware
13. [`Makefile`](Makefile): how it's all built and tested

## Building and running

No build tools? Every commit to `main` that passes CI is published under
[Releases](https://github.com/rarugitu/os/releases): an ISO for Parallels, a USB-stick
image and SD-card files for the Raspberry Pi 4, and a kernel for QEMU, with short
instructions ([`docs/release.md`](docs/release.md)).

```sh
# Rust:           https://rustup.rs (rustup then installs the version in rust-toolchain.toml)
# macOS:          brew install llvm qemu, then add $(brew --prefix llvm)/bin to your PATH
# Debian/Ubuntu:  sudo apt install llvm qemu-system-arm make python3

make run      # build and boot in QEMU (quit with Ctrl-A, then x)
make run-screen  # the same, plus a window showing Heniek's screen (needs QEMU's UEFI firmware)
make test     # boot headless and run the automated tests
make size     # check the image against the size budget
make loc      # count code lines against the line budget
make lint     # check the code conventions (header comments, no magic numbers, ...)
make gdb      # boot paused, ready for a debugger
```

Want to see a crash report? `make run KERNEL_TEST=brk`, `KERNEL_TEST=abort` or
`KERNEL_TEST=stack` (a kernel stack overflow hitting the guard page).

For the Raspberry Pi 4, add `BOARD=rpi4`: `make run BOARD=rpi4` boots QEMU's emulated
Pi 4 (`make run-screen BOARD=rpi4` shows its HDMI screen in a window). For a real one, `make image BOARD=rpi4` builds a disk image for a USB stick or SD
card, and `make usb DISK=/dev/diskN` writes it (see [`docs/usb.md`](docs/usb.md); the
wiring is in [`board/README.md`](board/README.md)).

On a Mac with Parallels Desktop: `make parallels-setup` once, then `make parallels`
(see [`docs/parallels.md`](docs/parallels.md)).

## Design documents

Everything above is specified in [`prd/`](prd/README.md):

- [0000 — Vision & scope](prd/0000-vision.md): goals, non-goals, milestones, budgets
- [0006 — Code style, comments & layout](prd/0006-code-style-and-layout.md): how the code is written for learners
- [0001 — Boot & serial console](prd/0001-boot-and-console.md) (M1)
- [0002 — Interactive shell](prd/0002-shell.md) (M2)
- [0003 — Build, test & CI](prd/0003-build-test-ci.md) (M1–M3)
- [0005 — Kernel/user isolation](prd/0005-user-mode-isolation.md) (M3)
- [0007 — Running under Parallels Desktop](prd/0007-parallels.md) (M5)
- [0008 — Booting from a USB stick](prd/0008-usb-stick.md) (M6, draft)
- [0009 — A console on the screen: HDMI on the Pi, the window in Parallels](prd/0009-hdmi-console.md) (M6)
- [0010 — USB keyboard and mouse](prd/0010-usb-input.md) (M6: QEMU, Parallels and the Pi 4)
- [0011 — An idle CPU: sleeping between key presses](prd/0011-idle-cpu.md) (M7, implemented)
- [0012 — Heniek in Rust](prd/0012-rust.md) (after M7)
- [0004 — Raspberry Pi port](prd/0004-raspberry-pi.md) (M4)

## License

[MIT](LICENSE)

The screen font in `lib/font.rs` is [Spleen](https://github.com/fcambus/spleen) by
Frederic Cambus, under the BSD 2-clause licence; its notice is kept in that file.
