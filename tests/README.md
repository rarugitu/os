# tests/ — automated boot and shell tests

`make test` boots Heniek in QEMU, types into its serial console and checks the
replies, with no human at the keyboard (PRD 0003, TST-1 to TST-9).

- `run.py` is the test runner (Python 3, standard library only). It starts a fresh QEMU
  for each case file and prints `PASS` or `FAIL` for each one. If a file fails, it also
  prints the whole serial transcript so you can see what went wrong.
- `*.txt` are the case files: the tests themselves, written as data.
- `test_*.py` are unit tests of the host tools (Python `unittest`). `test_write_image.py`
  feeds `make usb`'s safety checks recorded disk descriptions (PRD 0008 TST-14).
- `make image-check BOARD=rpi4` checks the USB stick image with `sfdisk`, `fsck.vfat`
  and `mtools`, then runs the Pi cases on the kernel copied back out of it (TST-11, TST-12).

| Case file | Kernel build | What it checks |
|-----------|--------------|----------------|
| `boot.txt` | normal | the banner, the prompt, `poweroff` |
| `boot_el2.txt` | normal, started at EL2 | the drop from EL2 to EL1 |
| `shell.txt` | normal | every command and line-editor key |
| `reboot.txt` | normal | `reboot` restarts the machine |
| `isolation.txt` | normal | every `fault KIND` is caught (M3) |
| `syscalls.txt` | `TEST_SYSCALLS=1` | bad system-call arguments are rejected (M3) |
| `crash_brk.txt` | `KERNEL_TEST=brk` | a kernel exception gives a register dump |
| `crash_abort.txt` | `KERNEL_TEST=abort` | a bad kernel memory access is reported |
| `crash_stack.txt` | `KERNEL_TEST=stack` | a kernel stack overflow hits the guard page (M3) |
| `efi.txt` | normal, inside the EFI loader, under QEMU + UEFI firmware | the UEFI boot path (M5); `boot_el2.txt` also runs with the firmware at EL2 |
| `efi_screen.txt` | the same, with a display (`-device ramfb`) | the screen through GOP and the boot info record, as in Parallels (M6) |
| `screen.txt` | normal, Pi only | the HDMI screen: banner, echo, fault reports, scrolling (M6) |
| `noscreen.txt` | `KERNEL_TEST=noscreen`, Pi only | the GPU refuses a screen: "Screen: none", the serial shell still works (M6) |
| `usb.txt` | normal, with `qemu-xhci`, `usb-kbd` and `usb-mouse` | typing on a USB keyboard, the line editor, the `mouse` command (M6) |
| `usb_none.txt` | normal, `qemu-xhci` with nothing plugged in | "usb: no devices", `mouse` says "no mouse" (M6) |
| `usb_nocontroller.txt` | normal, no USB controller | "usb: no USB controller" (M6) |
| `usb_hotplug.txt` | normal, `qemu-xhci`; the test plugs devices in and out | keyboards and mice arriving and leaving while the shell runs (M6) |
| `usb_baddesc.txt` | `KERNEL_TEST=baddesc`, with `usb-kbd` | a device with a broken descriptor is turned away safely (M6) |
| `hidparse.txt` | `KERNEL_TEST=hidparse` (with `tests/hidparse.rs`) | the report descriptor parser, on Parallels' recorded descriptors: absolute and relative pointers (M6) |
| `rpi4_nopcie.txt` | the Pi kernel under QEMU `raspi4b` (no PCIe controller there) | the probe notices the missing PCIe controller, and the shell runs without USB (M6) |
| `usb_hub.txt` | normal, `qemu-xhci` with hubs three deep, a keyboard at the bottom and a mouse; the test also plugs devices and hubs in and out | hubs: enumerating behind them, typing through them, hot-plug behind a hub, a hub pulled out with a keyboard on it, a fourth hub refused (M6). QEMU's hubs are full speed, so high-speed hubs' transaction translators are only tested on a real Pi. |
| `usb_lostreport.txt` | `KERNEL_TEST=lostreport`, with `usb-mouse` | a failed report is reported, and the mouse keeps working (M6) |
| `efi_usb_reboot.txt` | like `efi_usb.txt`, but `reboot` restarts the machine | USB still works after a reboot (M6) |
| `idle.txt` | normal, every QEMU machine (also GICv3, and the Pi's `raspi4b`) | the GIC is found, the CPU sleeps at the prompt (`% CPU < 25`), `info` shows the idle time (M7) |
| `stop.txt` | normal, every QEMU machine | `spin` and Ctrl+C over serial; keys typed meanwhile are kept (M7). `usb.txt` does Ctrl+C on the USB keyboard, and checks the CPU during `mouse` |
| `efi_usb.txt` | inside the EFI loader, with ramfb, `qemu-xhci`, a keyboard, a tablet and a USB stick | USB through UEFI, as in Parallels: the absolute pointer, a SuperSpeed device (M6) |

Run by hand: `python3 tests/run.py --cmd "<qemu command>" tests/shell.txt`
(add `--verbose` to see each step). `make test` passes the right QEMU command for you.

## Case file format

    # comment            blank lines and lines starting with # are ignored
    < REGEX              wait (up to 5 s) until REGEX appears after the previous match
    > TEXT               type TEXT and press Enter (sends TEXT + "\r")
    ~ TEXT               type TEXT exactly, after decoding escapes like \x7f \x03 \r \\
    = N                  wait for QEMU to exit and check that its exit status is N
    ? REGEX              wait until REGEX appears on the guest's screen (QEMU screenshots)
    ! COMMAND            control QEMU: a monitor command, `type TEXT`, or raw QMP JSON
    % CPU < N            QEMU must use less than N% of a CPU core over 2 s (PRD 0011)

Regexes use Python's `re.MULTILINE`, and `\r` is removed from the output first, so
`^` and `$` match line starts and ends. A whole file must finish within 30 s.
End each file with `> poweroff` and `= 0`, so a hang counts as a failure (TST-5).

`!` steps use the virtual machine's USB keyboard and mouse, or plug devices in (PRD 0010
TST-18). `! sendkey ret` presses Enter, `! type echo hi` presses the keys for "echo hi",
`! mouse_move 20 -10` moves the mouse, `! device_add usb-kbd,id=k1` plugs in a keyboard.
A line starting with `{` is sent as it is, as QMP JSON: `input-send-event` moves a tablet
to an absolute position. A human-monitor command that answers with any text fails the step.

`?` steps read the screen instead of the serial port: the runner opens QEMU's monitor,
takes a screenshot, and turns it into text with `tools/screen_text.py`, one line per row
of characters, again and again until the regex matches. `\Z` matches the end of the
bottom row, so `^last line$\n> ?\Z` checks what's at the bottom of the screen.
