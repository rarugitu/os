# Running Grazie in Parallels Desktop

Grazie runs in a Parallels Desktop virtual machine on an Apple Silicon Mac. Any edition
works, including Standard, which has no command-line tool: you create the VM once by
hand (about five minutes), and from then on one command builds, boots and connects.

## What you need

- An Apple Silicon Mac with Parallels Desktop (Standard, Pro or Business).
- The build tools from the main README: `brew install llvm lld qemu`, plus the `PATH` line.

## One-time setup

Run `make parallels-setup`. It builds the boot image and prints these steps with your
real paths filled in:

1. In Parallels Desktop: **File > New... > Install Windows, Linux or macOS from an image
   file**, and choose `build/parallels/grazie.iso`. If Parallels can't detect an OS,
   pick "Other Linux" or "Other OS".
2. Name the VM **Grazie** and tick **Customize settings before installation**.
3. In the configuration window:
   - **CPU & Memory:** 1 processor, 256 MB (more is fine).
   - **Network:** remove it; Grazie has no network driver.
   - **Add (+) > Serial Port:** source **Socket**, name `/tmp/grazie-serial.sock`,
     mode **Server**, so Parallels creates the socket and `make parallels` connects to it.
   - **Boot Order:** CD/DVD first.
4. Close the window and click **Continue**. The VM's window shows
   "Grazie EFI loader: starting Grazie on the serial port." That's all it will show:
   Grazie's console is the serial port.

## Every time after that

```sh
make parallels
```

This rebuilds `build/parallels/grazie.iso` **in place** (the VM keeps pointing at the
same file), starts the VM if it isn't running, and connects this terminal to Grazie:

```
Connected to Grazie's serial port. Press Enter for a prompt; Ctrl-] disconnects.
> info
CPU          : ...
```

- **Ctrl-]** disconnects; the VM keeps running. `make parallels` reconnects.
- `poweroff` stops the VM. `reboot` restarts it, which also boots a newer build if
  you rebuilt the image in the meantime.
- `make test BOARD=parallels` runs the automated boot and isolation tests against the VM.

Settings you can override: `PARALLELS_VM=<path to Grazie.pvm>` (default
`~/Parallels/Grazie.pvm`) and `PARALLELS_SOCKET=<socket path>`.

## When something goes wrong

The loader checks what it can before handing over, and says so on the VM's screen:

| The VM window says | Meaning | What to do |
|--------------------|---------|------------|
| `ERROR: the firmware says the UART is at X, but board/parallels.h says Y` | Parallels moved its serial port | Put X into `BOARD_UART_BASE` and `BOARD_DEVICE_BASE` in `board/parallels.h`, and open an issue |
| `ERROR: memory ... isn't free`, then a list of free ranges | The kernel's fixed address is taken in this VM | Report the list; the addresses live in the Makefile (`KERNEL_BASE`, `USER_BASE`) |
| Nothing from Grazie at all | The VM didn't boot the ISO | Check that CD/DVD is first in the boot order and that the ISO is attached |
| `make parallels` says the serial socket didn't appear | The VM isn't running, or its serial port isn't the socket | Start the VM and check step 3 above |

`make parallels LOADER_DEBUG=1` makes the loader also list the free memory ranges on every boot.

## Other ways to run Grazie on a Mac

- **QEMU** (no VM to set up): `make run`, after `brew install qemu`.
- **UTM** (a free Mac app built on QEMU): create a "virt" ARM64 VM in emulation mode,
  and boot `build/qemu-virt/kernel.elf` as its kernel image.
