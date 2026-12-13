# Running Heniek in Parallels Desktop

Heniek runs in a Parallels Desktop virtual machine on an Apple Silicon Mac. Any edition
works, including Standard, which has no command-line tool: you create the VM once by
hand (about five minutes), and from then on one command builds, boots and connects.

## What you need

- An Apple Silicon Mac with Parallels Desktop (Standard, Pro or Business).
- The build tools from the main README: Rust from [rustup.rs](https://rustup.rs) (the first
  build then downloads the exact version and targets in `rust-toolchain.toml`), and
  `brew install llvm qemu`. Homebrew keeps its LLVM off the `PATH`, so add
  `export PATH="$(brew --prefix llvm)/bin:$PATH"` to your shell profile: `make` needs
  `llvm-objcopy` and `llvm-size` from it.

## One-time setup

Run `make parallels-setup`. It builds the boot image and prints these steps with your
real paths filled in:

1. In Parallels Desktop: **File > New... > Install Windows, Linux or macOS from an image
   file**, and choose `build/parallels/heniek.iso`. If Parallels can't detect an OS,
   pick "Other Linux" or "Other OS".
2. Name the VM **Heniek** and tick **Customize settings before installation**.
3. In the configuration window:
   - **CPU & Memory:** 1 processor, 256 MB (more is fine).
   - **Network:** remove it; Heniek has no network driver.
   - **Add (+) > Serial Port:** source **Socket**, name `/tmp/heniek-serial.sock`,
     mode **Server**, so Parallels creates the socket and `make parallels` connects to it.
   - **Boot Order:** CD/DVD first.
4. Close the window and click **Continue**. The VM's window shows
   "Heniek EFI loader: starting Heniek.", and a moment later Heniek's console: the
   banner, the `usb:` lines for the VM's keyboard and mouse, and the `>` prompt. Click
   into the window and type: the keys reach the shell through Heniek's USB driver
   (PRD 0010), and a hand pointer follows your mouse or trackpad (try `mouse`). The
   serial port, with `make parallels` below, works at the same time.

## Every time after that

```sh
make parallels
```

This rebuilds `build/parallels/heniek.iso` **in place** (the VM keeps pointing at the
same file), starts the VM if it isn't running, and connects this terminal to Heniek:

```
Connected to Heniek's serial port. Press Enter for a prompt; Ctrl-] disconnects.
> info
CPU          : ...
```

- Everything you see in the terminal also appears in the VM's window (1024×768, 128×48
  characters), with the banner in cyan and fault reports in yellow (PRD 0009).
- **Ctrl-]** disconnects; the VM keeps running. `make parallels` reconnects.
- `poweroff` stops the VM. `reboot` restarts it, which also boots a newer build if
  you rebuilt the image in the meantime.
- `make test BOARD=parallels` runs the automated boot and isolation tests against the VM.

Settings you can override: `PARALLELS_VM=<path to Heniek.pvm>` (default
`~/Parallels/Heniek.pvm`) and `PARALLELS_SOCKET=<socket path>`.

## When something goes wrong

The loader checks what it can before handing over, and says so on the VM's screen:

| The VM window says | Meaning | What to do |
|--------------------|---------|------------|
| `ERROR: the firmware says the UART is at X, but board/parallels.h says Y` | Parallels moved its serial port | Put X into `BOARD_UART_BASE` and `BOARD_DEVICE_BASE` in `board/parallels.h`, and open an issue |
| `ERROR: memory ... isn't free`, then a list of free ranges | The kernel's fixed address is taken in this VM | Report the list; the addresses live in the Makefile (`KERNEL_BASE`, `USER_BASE`) |
| `No usable screen (GOP)` | The VM's firmware offers no framebuffer | Heniek still runs, on the serial port only. Check **Hardware > Graphics** is on its default setting, and report what it is |
| The loader's messages stay, but no Heniek banner appears in the window | The window doesn't show the firmware's framebuffer after the loader hands over (PRD 0009 V7) | Heniek is still running on the serial port. Report your **Hardware > Graphics** setting |
| Nothing from Heniek at all | The VM didn't boot the ISO | Check that CD/DVD is first in the boot order and that the ISO is attached |
| `make parallels` says the serial socket didn't appear | The VM isn't running, or its serial port isn't the socket | Start the VM and check step 3 above |
| The keyboard or the pointer doesn't work, or stops working | Something in Parallels' USB devices we don't handle yet (PRD 0010 V8) | Run `make parallels USB_DEBUG=1`: the kernel then prints what the devices say (descriptors, port changes, every report). Send that output with an issue |

`make parallels LOADER_DEBUG=1` builds a loader that first prints a report of the machine:
the ACPI tables, the screen modes (GOP), every PCI device, and what's plugged into the USB
controller, then the free memory ranges. It appears on the VM's window **and** in the
`make parallels` terminal, so you can copy it. (Run `make parallels` again without
`LOADER_DEBUG` to go back to the normal loader; type `reboot` in Heniek to boot it.)

## Other ways to run Heniek on a Mac

- **QEMU** (no VM to set up): `make run`, after `brew install qemu`.
- **UTM** (a free Mac app built on QEMU): create a "virt" ARM64 VM in emulation mode,
  and boot `build/qemu-virt/kernel.elf` as its kernel image.
