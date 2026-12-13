# 0010 — USB keyboard and mouse

- Status: Implemented, verified on a Raspberry Pi 4 and in Parallels
- Owner: @rarugitu
- Milestone: M6 (Stick, Screen and USB), after 0009 (HDMI console)
- Last updated: 2026-12-13

## Summary

Let you use a Raspberry Pi 4 running Heniek with just a **USB keyboard** and an HDMI
screen: no serial adapter needed. A **USB mouse** moves a pointer on the screen, and a new
`mouse` shell command shows its position and buttons live (0008 D5).

This is the biggest step since the MMU. On the Pi 4, the USB-A ports aren't connected to
the main chip. They hang off a **VL805 USB 3 controller** on the Pi's **PCI Express** bus,
and on the way to the ports there's also a USB 2 **hub** chip. So to read one key press,
Heniek needs five layers, each a small driver with one job:

```
keyboard / mouse          HID "boot protocol": 8-byte key reports, 3-byte mouse reports
   └─ USB hub             the Pi's built-in USB 2 hub (and hubs inside keyboards)
        └─ USB core       enumeration: give the device an address, read its descriptors
             └─ xHCI      the USB 3 controller: rings of commands and transfers in RAM
                  └─ PCIe the bus the controller sits on: config space, a memory window
```

**In Parallels too** (D5): the VM's keyboard and mouse reach the guest as USB devices on
a virtual xHCI controller, so the same USB, hub and HID code runs there. Only the bottom
layer differs: Parallels' PCIe needs no bring-up (it's standard ECAM, found through the
ACPI MCFG table, like QEMU's), and its firmware has already given the controller its
addresses.

Teaching chapters: how PCI devices are found and given addresses, how a modern controller
works through **rings in shared memory** instead of registers, how USB devices introduce
themselves (descriptors), and how a key press becomes a character.

## Goals

- A Pi 4B with a USB keyboard and an HDMI screen runs the shell with no serial adapter.
  Typing works in all four USB ports, directly or through up to two hubs below the Pi's built-in one (D4).
- A USB mouse moves a pointer on the screen. `mouse` prints the position and buttons as
  they change, until you press a key.
- Serial input keeps working alongside the keyboard. Whichever has a character, the shell
  gets it.
- No interrupts yet. The kernel **polls** the controller while it waits for input, which is
  how the serial console already works.
- CI tests the xHCI, USB, hub and HID code under QEMU `virt` (`qemu-xhci`, `usb-kbd`,
  `usb-mouse`, `usb-hub`), typing through QEMU's monitor. Only the Pi's PCIe bring-up
  needs real hardware.
- In a Parallels VM, typing in the VM's window reaches the shell, and the Mac's mouse or
  trackpad moves the pointer in it (PCI-5, USB-7, HID-7).
- A USB problem never stops the boot: Heniek reports it and carries on.

## Non-goals

- USB storage, network, audio, or any device class other than keyboards and pointing
  devices. General report-protocol HID parsing (gaming mice, media keys) is out too; only
  the absolute pointer of HID-7 reads a report descriptor, and only for X, Y and buttons.
- Interrupts (MSI). SuperSpeed (USB 3) is supported only as far as keyboards and pointing
  devices need it, because Parallels presents its keyboard and mouse as SuperSpeed devices
  (USB-8); no SuperSpeed hubs, streams or bursts beyond what those need.
- The USB-C port (it's a different controller, DWC2, used for power).
- Keyboard layouts other than US ANSI (D2); Unicode characters.
- Mouse support in user programs beyond the `mouse` command's system call.
- Parallels input devices that aren't USB (for example virtio input), unless the probe
  (V7) shows that's all Parallels offers: then this PRD gets a new section first.

## How the pieces fit on a Pi 4B, in Parallels and in CI

| Layer | On a Pi 4B | In a Parallels VM | Under QEMU `virt` (CI) |
|-------|------------|-------------------|------------------------|
| PCIe host | Broadcom STB PCIe controller at `0xFD50_0000`. It needs a reset and link training, and its config space is reached through an index/data register pair. | Standard ECAM. Its address comes from the ACPI MCFG table, read by the EFI loader and passed in the boot info record (0009 PAR-2). | Standard ECAM: at a fixed address with `make run`, from MCFG when started through UEFI. |
| Memory window | CPU `0x6_0000_0000` → PCI `0xF800_0000` (outbound). PCI addresses 0–3 GiB → RAM (inbound, for DMA). | ECAM at `0x0230_0000`, bus 0 only. The firmware has already assigned the controller's BAR: keep it. | Assigned by us with `make run` (`0x1000_0000–0x3EFE_FFFF`); by edk2 under UEFI (it chose `0x80_0000_4000` in our probe). |
| USB controller | VL805 (PCI ID `1106:3483`) on bus 1. On newer boards the GPU loads its firmware when told, through the mailbox (tag `0x0003_0058`). | An NEC uPD720200 xHCI (`1033:0194`) at `00:03.0`, 14 ports, registers at `0x1401_1000` (V7). | `qemu-xhci`. |
| First hub | VIA VL817-style USB 2 hub on the VL805's USB 2 root port: every keyboard and mouse sits behind it. | None: two devices directly on root ports 1 and 2 (V7). | `-device usb-hub`, optional per test. |
| Pointing device | A USB mouse: relative movement, boot protocol. | One of the two **SuperSpeed** devices; probably an absolute "tablet", so the pointer follows the Mac's cursor (V8, HID-7). | `usb-mouse` (relative) and `usb-tablet` (absolute). |

So **hub support is required** on the Pi, not optional. Keyboards and mice are low-speed
or full-speed devices behind a high-speed hub, so the controller needs that hub's
**transaction translator** details in each device's slot context. That is the trickiest
part to get right (V4).

## Design overview

```
console_getc()                         kernel/console.c: poll UART, then USB, until a char
  └─ usb_poll()                        drivers/usb.c: run the controller's event ring once
       ├─ new device on a port?  ──▶   enumerate: reset port → Enable Slot → Address Device
       │                                 → device descriptor → configuration → Set Config
       │                                 → hub? (drivers/usb_hub.c)  → keyboard/mouse? (drivers/hid.c)
       ├─ keyboard report        ──▶   drivers/hid.c: new keys pressed → characters (US map),
       │                                 Shift/Ctrl, auto-repeat from the timer
       └─ mouse report           ──▶   drivers/hid.c: move the pointer (drivers/screen.c draws it)

drivers/xhci.c        the controller: reset, rings, contexts, commands, transfers
drivers/pci.c         finding devices, BARs, enabling memory access; two host back-ends:
board/rpi4-pcie.c       Broadcom STB bring-up (Pi 4 only)
board/qemu-virt.c       ECAM base address (QEMU virt)
```

- **DMA memory:** the controller reads and writes its rings and buffers itself. They live
  in one static, page-aligned pool, mapped **normal non-cacheable** (the MAIR slot from
  0009). No cache maintenance is needed, which matters for learners: one less invisible
  rule.
- **Polling, not interrupts:** the event ring is checked whenever the console waits for
  input, and when `mouse` asks. A slow poll only delays a key, it never loses one: the
  controller queues events in RAM.
- **Mouse pointer:** a 16×19 pointing hand (D6) drawn over the text. When it moves, the
  screen redraws the text cells it covered from its grid, then draws it at its new place.
  Text drawn under it covers it, so the screen draws it again afterwards.
- **The `mouse` command** uses a new system call, `SYSCALL_MOUSE` (6). It fills a user
  struct `{x, y, buttons, key_waiting}`, checked by `uaccess`. The command prints a line
  whenever the state changes, and stops when a key is waiting.

## Requirements

### PCIe

| ID | Priority | Requirement |
|----|----------|-------------|
| PCI-1 | P0 | `drivers/pci.c` finds the xHCI controller (class `0x0C0330`) on bus 0/1. It assigns BAR0 an address in the board's memory window, and enables memory access and bus mastering. |
| PCI-2 | P0 | `board/rpi4-pcie.c` brings up the Pi 4's PCIe host: resets, waits for the link (with a timeout), and sets the outbound and inbound windows. It reaches config space through the index/data registers. A failed link prints `pcie: no link` and skips USB. Where no controller answers at all (QEMU's `raspi4b`), a probe notices it first: `usb: no USB controller (no PCIe controller answered)`. |
| PCI-3 | P0 | After the link is up, the Pi tells the GPU firmware to load the VL805's firmware (mailbox tag `0x0003_0058`, with the device's bus/device/function), and waits for it. |
| PCI-4 | P0 | QEMU `virt` uses ECAM at its fixed address, so the same `pci.c` and `xhci.c` run in CI. |
| PCI-5 | P0 | Boards started through UEFI (`parallels`, and `qemu-virt` under edk2) take the ECAM address and bus range from the boot info record. A BAR the firmware already assigned is kept as it is; only an unassigned (zero) BAR gets an address from the board's window. The kernel maps the BAR's 2 MiB block as device memory, wherever it is. |

### xHCI and USB

| ID | Priority | Requirement |
|----|----------|-------------|
| USB-1 | P0 | `drivers/xhci.c`: controller reset; one command ring, one event ring (one segment); the device context array; scratchpad buffers if the controller asks. Every wait has a timeout. |
| USB-2 | P0 | Port handling: detect connect, reset the port, read the speed. Then Enable Slot, Address Device (with route string and hub/TT fields for devices behind hubs), and read the device descriptor. |
| USB-3 | P0 | Read the configuration descriptor (bounded, length-checked: a broken device can't make the kernel read past the buffer). Find a HID boot interface (class 3, subclass 1, protocol 1 keyboard / 2 mouse) or a hub (class 9). Set Configuration and configure its interrupt-IN endpoint. |
| USB-4 | P0 | `drivers/usb_hub.c`: hub descriptor, port power, port reset, and port status for its downstream ports. Hubs nest up to two levels below the Pi's built-in hub (D4). Each hub's status endpoint is polled, so port changes behind it are noticed (USB-5). |
| USB-5 | P0 | Hot-plug (D3): devices connected or removed after boot are noticed on the next poll. A removed keyboard or mouse frees its slot. |
| USB-6 | P0 | Boot messages, one line per device: `usb: keyboard on port 1.2` (port 2 of the hub on port 1), `usb: hub with 4 ports on port 1`, `usb: mouse on port 3`, `usb: unsupported device 0x0781:0x5581 (class 8) on port 1`. |

| USB-7 | P0 | **Taking the controller from the firmware:** UEFI firmware uses the xHCI controller itself (for its own keyboard). Before resetting it, the driver follows the "USB legacy support" capability: it sets "OS owned" and waits (with a timeout) until the firmware clears "BIOS owned" (xHCI 1.2, section 4.22.1). This is needed on every UEFI machine, harmless elsewhere. |
| USB-9 | P0 | **Failed reports** (added after the first Parallels run): a report that ends in an error prints `usb: tablet on port 1: a report failed (code N)` with the controller's completion code, and the endpoint is restarted (Reset or Stop Endpoint, then Set TR Dequeue Pointer). After three failures in a row the device is given up on, with a message. Before, the device went quiet without a word. |
| USB-8 | P0 | **SuperSpeed devices** (Parallels' keyboard and mouse): a port reporting speed 4 gets a slot context with that speed and route string 0; endpoint 0's maximum packet size is 512 bytes (the device descriptor's `bMaxPacketSize0` is an exponent, 9, for SuperSpeed); the configuration descriptor's SuperSpeed endpoint companion descriptors are skipped correctly, and their `bMaxBurst` goes into the endpoint context. QEMU's keyboard and tablet are only high speed, so CI enumerates a SuperSpeed `usb-storage` device instead: it must be identified and reported as unsupported, which exercises the whole SuperSpeed path (TST-25). |

### Keyboard and mouse

| ID | Priority | Requirement |
|----|----------|-------------|
| HID-1 | P0 | Keyboards: SET_PROTOCOL (boot) and SET_IDLE. 8-byte reports become characters: letters, digits, symbols, Shift, Caps Lock, Enter, Backspace, Tab, Escape, and Ctrl+letter as control codes. Arrow keys become `ESC [ A`–`D`, as from a serial terminal. |
| HID-2 | P1 | Auto-repeat in software: after 500 ms held, repeat 30 times a second, timed with the system timer. |
| HID-3 | P0 | Mice: boot-protocol reports (buttons, dx, dy) move a pointer kept inside the screen. Its position starts at the screen's centre. |
| HID-4 | P0 | The pointer is drawn on the screen (0009) and never damages text: what's under it is drawn again from the screen's text grid when it moves. |
| HID-5 | P0 | `SYSCALL_MOUSE` (6) and the `mouse` command: prints `x=… y=… buttons=L-R` on each change and returns on any key. With no mouse, it prints `no mouse` and returns. |
| HID-6 | P0 | `kernel/console.c` input: the UART first, then the USB keyboard. Both always work. |
| HID-8 | P0 | **Devices with several HID interfaces** (added after the Parallels runs, V8): up to two interfaces per device are used, each with its own interrupt endpoint and report layout. A pointer's X and Y may be absolute or relative (the descriptor's input flags say which), and an interface's reports are told apart by report ID. Parallels' pointer has an absolute interface and a relative one, and uses the relative one after a guest reboot. |
| HID-7 | P0 | **Absolute pointers (tablets)**, which have no boot protocol: the driver reads the HID report descriptor just far enough to find the X and Y fields (Generic Desktop page, with their logical maximum) and the buttons, and scales X and Y to the screen. Anything else in the descriptor is skipped. The `mouse` command works the same for both kinds. |

### Testing

| ID | Priority | Requirement |
|----|----------|-------------|
| TST-18 | P0 | `tests/run.py` gets a step `! <monitor command>`, which sends a line to the QEMU monitor (`sendkey`, `mouse_move`, `mouse_button`) over a Unix socket. |
| TST-19 | P0 | `tests/usb.txt` (QEMU `virt` with `qemu-xhci`, `usb-kbd`, `usb-mouse`): checks the boot messages. Types `echo hi` and Enter with `sendkey`, and expects `hi`. Runs `mouse`, moves and clicks with the monitor, and expects the reported changes. |
| TST-20 | P0 | `tests/usb_hub.txt`: the same keyboard behind `usb-hub` nested three deep under QEMU: one hub standing in for the Pi's built-in hub, plus the two levels below it (D4). |
| TST-23 | P0 | `tests/usb_hotplug.txt`: QEMU's monitor adds and removes devices while the shell runs (`device_add usb-kbd,id=k2`, `device_del k2`, and the same for a mouse and a hub with a keyboard). Heniek prints the attach and detach messages, and typing works on the new keyboard. |
| TST-21 | P1 | `tests/usb_none.txt`: `qemu-xhci` with no devices, and also no controller at all. The shell works over serial, and the messages say so. |
| TST-25 | P0 | The UEFI path: `tests/efi_usb.txt` under QEMU `virt` + edk2 + `qemu-xhci` + `usb-kbd` + `usb-tablet`, booted through the EFI loader. Checks the firmware hand-over (USB-7), the ECAM address from the boot info record (PCI-5), typing with `sendkey`, and the absolute pointer (HID-7) with `mouse_move`. A SuperSpeed `-device usb-storage` on the same controller checks USB-8. |
| TST-26 | P0 | A `KERNEL_TEST=lostreport` build pretends the third report failed: `tests/usb_lostreport.txt` checks the message and that the mouse keeps moving (USB-9). |
| TST-27 | P0 | `tests/efi_usb_reboot.txt`: the UEFI path again, with `reboot` restarting the machine: the tablet and keyboard work before and after, after the firmware has taken the controller back from Heniek. |
| TST-28 | P0 | A `KERNEL_TEST=hidparse` build runs the report descriptor parser on Parallels' recorded descriptors and feeds it absolute and relative reports (`tests/hidparse.c`, `tests/hidparse.txt`): QEMU has no device with both kinds (HID-8). |
| TST-34 | P0 | `tests/rpi4_nopcie.txt`: the Pi kernel under QEMU `raspi4b`, which has no PCIe controller, reports that and runs the shell (PCI-2). The bring-up itself needs a real Pi (V1–V4). |
| TST-22 | P1 | A `KERNEL_TEST=baddesc` build corrupts a configuration descriptor right after reading it. The kernel must reject that device with a message, and not crash. |

## Acceptance criteria

- On a Pi 4B booted from the 0008 stick, with HDMI (0009), a USB keyboard and a USB mouse,
  and **no serial adapter**:
  - you can run every shell command, including `fault kread` and `poweroff`;
  - the pointer follows the mouse, and `mouse` reports it;
  - both work in each of the four ports.
- The same works with the keyboard behind an external USB hub, and behind a hub inside another hub (D4).
- Unplugging and re-plugging the keyboard and the mouse works, in every port and behind
  a hub, with no reboot (USB-5, D3).
- In a Parallels VM: with the VM's window focused, typing reaches the shell, and the
  pointer in the window follows the Mac's mouse or trackpad; `mouse` reports it.
- CI: `tests/usb.txt`, `tests/usb_hub.txt` and `tests/efi_usb.txt` pass on both
  toolchains, and every earlier test still passes.
- `make size`, `make loc` and `make lint` pass within M6's 64 KiB / 5,500 lines (0008 D6).

## Technical notes

- **T1, size estimate:** PCIe core + ECAM ~150 lines, Pi 4 PCIe bring-up ~250, xHCI ~1,100,
  USB core ~300, hubs ~200, HID + US keymap ~250, pointer + syscall + command ~120. That's
  about 2,400 lines, which together with 0009's ~450 fits 5,500.
- **T2, no copying from GPL code:** the Linux drivers (`pcie-brcmstb.c`, `xhci-*`), and
  Circle's bare-metal Pi 4 USB stack, are good references for register sequences. But
  they're GPL, so Heniek's MIT code is written from the specs and our own reading, not
  copied. Every magic number gets a comment naming its source.
- **T3, DMA addresses:** with the inbound window mapping PCI address 0 to RAM address 0, the
  addresses the controller uses are the same as Heniek's physical addresses (V2). QEMU
  `virt` is identity-mapped.
- **T4, page tables:** the Pi's outbound window at `0x6_0000_0000` is above 4 GiB. Heniek's
  39-bit address space covers it with one extra 2 MiB device block. On QEMU, the window sits
  in the existing low device area, which gets wider.
- **T5, QEMU monitor:** tests currently run QEMU with `-monitor none`. USB and screen tests
  use `-monitor unix:<socket>,server,nowait`. The runner opens it only when a case file
  has `!` or `?` steps.

- **T6, Parallels and Linux:** some Linux versions need `xhci_hcd.quirks=0x40` in
  Parallels ARM VMs to keep the keyboard working. In Linux that quirk means "broken MSI
  interrupts". Heniek polls and never uses MSI, so it isn't affected, but it's a hint that
  Parallels' xHCI has rough edges: the hand-over (USB-7) and every wait need timeouts.
- **T8, addresses above 512 GiB** (done: 48-bit page tables with a level-0 table, see the
  implementation notes): under QEMU + edk2, the firmware puts the xHCI's 64-bit
  BAR at `0x80_0000_4000` (512 GiB), just beyond Heniek's 39-bit address space (cpu/mmu.c,
  `T0SZ` = 25). TST-25 needs either a wider address space (40 bits, which with 4 KiB pages
  means two level-1 tables side by side, or a level-0 table) or moving that BAR below 4 GiB. Parallels' BAR (`0x1401_1000`)
  and the Pi's window (T4) are fine. The ECAM address already reaches the kernel in the
  boot info record (0009, implemented).
- **T7, size for Parallels:** the loader grows by the MCFG lookup (about 20 lines; the GOP
  part is 0009's). The kernel grows by PCI-5 (about 30 lines), USB-7 (about 25) and HID-7
  (about 120) and USB-8 (about 60). That still fits 5,500 lines.

## Implementation notes (M6, part 3a: Parallels and QEMU)

What was built, and where it differs from the text above. Part B, the Pi's PCIe bring-up
(PCI-2, PCI-3) and hubs (USB-4, TST-20), comes in a second change.

- **Files:** `drivers/pci.c` (PCI-1, PCI-4, PCI-5), `drivers/xhci.c` (USB-1, USB-7),
  `drivers/usb.c` (USB-2, USB-3, USB-5, USB-6, USB-8), `drivers/hid.c` (HID-1 to HID-3,
  HID-7). The pointer is in `drivers/screen.c` (HID-4), console input in
  `kernel/console.c` (HID-6), `SYSCALL_MOUSE` in `kernel/syscall.c` and the `mouse` command
  in `user/commands.c` (HID-5).
- **Order at boot:** `usb_find_controller()` scans PCI before the MMU is on (configuration
  space isn't mapped) and adds the controller's registers to the page tables with the new
  `mmu_add_region()`; `usb_init()` starts the controller and enumerates once the MMU is on.
  ECAM comes from the boot info record, or from `BOARD_PCIE_ECAM` (QEMU `virt`, where
  `make run` leaves BAR0 at 0 and the kernel gives it `BOARD_PCIE_WINDOW`). The Pi has
  neither yet and stays quiet.
- **Page tables (T8):** `cpu/mmu.c` now translates 48-bit addresses through a level-0
  table, so QEMU + edk2's BAR at 512 GiB is reached. The rings, contexts and buffers live in
  a `.dma` section of the kernel (`linker.ld`), mapped as uncached kernel pages.
- **Messages:** `usb: controller 1b36:000d at 00:01.0, 8 ports`, then one line per device
  (`usb: keyboard on port 5`, `usb: tablet on port 6`,
  `usb: unsupported device 0x46f4:0x0001 (class 8) on port 3`), or `usb: no devices`.
  Without a controller: `usb: no USB controller (none on the PCI bus)`. Unplugging prints
  `usb: keyboard removed from port 5`. A message that arrives while the shell waits for
  input starts on a new line (`console_start_line()`).
- **Port reset:** every port is reset before its device is enumerated, even a USB 3 port
  that already enabled itself (that's what Linux does too). The reset also resets the
  device, which may still be configured from before a reboot: after the first Parallels
  run, the tablet stopped after one report following a `reboot`. QEMU didn't show that,
  so the fix (with USB-9's messages, should it come back) is checked in Parallels (V8).
- **Hot-plug (USB-5):** port events set a bit per port; `usb_poll()` handles them. A port
  whose "connect status changed" bit is set while in use is detached first, so a quick
  unplug and re-plug is seen as both.
- **Keyboard:** the keys `\`/`|` and `#`/`~` (the ISO key) both exist. Escape is 0x1b,
  Backspace 0x7f. Auto-repeat runs in `hid_getc()`, only while the queue is empty.
- **Tablets (HID-7, HID-8):** the report descriptor parser follows usage page, logical
  maximum, report size, count and ID (with a bit position per report ID), usages and usage
  ranges, and input items, including whether they're relative.
- **Debugging:** `USB_DEBUG=1` (for example `make parallels USB_DEBUG=1`) prints each
  device's descriptors, every HID interface's report descriptor, port changes and every
  report, in hex. That's how V8 was answered. QEMU's tablet
  reports 0..32767 on each axis; the kernel scales that to the screen, or to 1024×768
  without one.
- **One interrupt endpoint per device:** the first HID interface with an interrupt-IN
  endpoint. A combined keyboard-and-touchpad device works as its first interface.
- **Tests:** `tests/run.py` speaks QMP instead of the human monitor, so `!` steps can send
  absolute tablet events (`input-send-event`); human-monitor commands still work
  (`! sendkey ret`), and `! type TEXT` presses the keys for TEXT. New case files:
  `usb.txt`, `usb_none.txt`, `usb_nocontroller.txt`, `usb_hotplug.txt`,
  `usb_baddesc.txt` and `efi_usb.txt` (TST-18, -19, -21, -22, -23, -25).

## Implementation notes (M6, part 3b: hubs)

- **Files:** hubs are in `drivers/usb.c` (USB-4), not a separate `usb_hub.c`: they reuse
  enumeration, and the hub part is about 200 lines. `drivers/xhci.c` gained
  `struct xhci_place` (controller port, route string, speed, TT slot and port) and
  `xhci_set_hub()`, which puts "hub", its port count and TT think time in the slot context
  with the status endpoint's Configure Endpoint.
- **Names (USB-6):** a device's place is written the way Linux does, `port 5.1.3`, instead
  of "(via hub 1)": the controller's port, then the hub port at each step down. A hub
  says `usb: hub with 8 ports on port 5`.
- **How it works:** a hub's ports are powered, then each is looked at once; later its
  status endpoint's bitmap marks ports with news, and `usb_poll()` handles them (GET_STATUS,
  clear C_PORT_CONNECTION, reset with SET_FEATURE(PORT_RESET) and wait for C_PORT_RESET,
  10 ms recovery). A low- or full-speed device right behind a high-speed hub gets that hub
  as its TT; behind a full-speed hub it keeps that hub's TT. Unplugging a hub removes
  everything whose route starts with its own.
- **Depth (D4):** a fourth hub in a chain prints `usb: hub too deep on port 5.1.1.2,
  skipped`. USB 3 hubs (SuperSpeed) are reported as unsupported (class 9): their USB 2 side,
  on the same socket, is used instead, which is enough for keyboards and mice.
- **Tests:** `tests/usb_hub.txt` (TST-20, and the hub part of TST-23).

## Implementation notes (M6, part 3c: the Pi's PCIe)

- **Files:** `board/rpi4-pcie.c` (PCI-2, PCI-3), with `board_pcie_start()` and
  `board_pcie_config()` declared in `board/board.h` for boards that define
  `BOARD_PCIE_CONTROLLER`. `drivers/pci.c` calls them instead of using ECAM, and adds
  `BOARD_PCIE_CPU_OFFSET` to the BAR it assigns, since the CPU sees PCIe address
  `0xC000_0000` at `0x6_0000_0000`.
- **The sequence** (from reading Linux's `pcie-brcmstb.c` and the Pi's device tree: T2):
  1. Reset the controller and PERST#, then let the controller go and power the SerDes.
  2. Set the inbound window to PCIe 0–4 GiB = RAM 0–4 GiB (128-byte bursts, as Linux does
     with the Pi's device tree), with the other two inbound windows off. Set the outbound
     window to CPU `0x6_0000_0000` = PCIe `0xC000_0000`, 1 GiB.
  3. Release PERST#, wait 100 ms, then up to 100 ms more for "PHY up" and "data link up".
  4. Program the root port as a bridge: buses 0/1/1, memory window `0xC000_0000`–`0xFFFF_FFFF`,
     no I/O or prefetchable window, memory and bus master on.
  5. If the VL805's firmware version (its config space, offset `0x50`) is 0, send mailbox
     tag `0x0003_0058` with `1 << 20` (bus 1, device 0), and wait up to 100 ms for a version.
- **Messages:** `pcie: link up, gen 2 x1`, `pcie: VL805 USB controller, firmware ...`, or
  `pcie: no link (state ...)` followed by `usb: no USB controller (the PCIe link didn't come
  up)`.
- **QEMU:** `raspi4b` has nothing at `0xFD50_0000`, and reading it is a synchronous
  external abort. `probe_read32()` (`cpu/vectors.S`) is a read whose fault is caught: the
  exception path recognises the probe's instruction and resumes at its "nothing there" exit.
  Used once, at boot, before any user program (it borrows `SP_EL0`).
- **First run on a real Pi** (2026-12-13): the link came up and the VL805 reported a
  firmware version, so steps 1–5 work. Then the xHCI asked for 31 scratchpad pages, more
  than the 16 Heniek had room for (QEMU and Parallels ask for few): `MAX_SCRATCHPADS` is
  64 now, and the linker checks that the kernel, `.dma` pages included, ends below user
  memory.
- **Second run:** `usb: device on port 1: the port didn't reset`. Every write to a port's
  status register wrote "port power" as 0, because the preserve mask left bit 9 out. QEMU
  and Parallels keep their ports powered whatever we write; the VL805 switched the port
  (and the Pi's hub on it) off. Fixed, and after switching a port on, the driver waits
  100 ms for its device to connect.
- **Third run: it works.** A keyboard and a mouse behind the Pi's own hub (`usb: hub with
  4 ports on port 1`, then `port 1.3` and `port 1.4`), also after `reboot`. That answers
  V1–V4: the link comes up, the VL805's firmware runs, DMA through the inbound window
  works, and slow devices behind the high-speed hub work through its TT.
- **Names (USB-6):** the mouse said `keyboard`: its first interface is a boot keyboard
  (many mice have one, for extra buttons), and a device was named after its first
  interface. Now it's named after all of them: `keyboard and mouse`.

## Alternatives considered

- **The USB-C port (DWC2 controller) instead of the VL805.** That needs no PCIe, but it's
  the power input: a keyboard there needs an adapter, and the Pi needs power another way.
  Not "plug in and go".
- **A USB-serial-like "keyboard over serial" only.** That's what we have. The owner asked
  for a real keyboard (0008 D5).
- **Interrupt-driven input (GIC + MSI).** It's the proper way, and a good future PRD
  together with the timer interrupt. Polling keeps M6 free of interrupt handling.
- **Report-protocol HID with a descriptor parser.** It works with every mouse's extra
  buttons and wheels, but it's much more code. Every keyboard and mouse supports the boot
  protocol.

## Decisions

| # | Question | Decision | Date |
|---|----------|----------|------|
| D1 | Keyboard input on the Pi | **A USB keyboard, in M6**, plus a USB mouse with an on-screen pointer and a `mouse` command (0008 D5). | 2026-12-13 |
| D2 | Keyboard layout | **US (ANSI) only.** It also covers every ASCII character of the Polish programmer's layout. | 2026-12-13 |
| D3 | Hot-plug | **Required (P0):** plugging and unplugging keyboards, mice and hubs after boot must work on the real Pi (USB-5, TST-23). | 2026-12-13 |
| D4 | Hub depth | **Two levels below the Pi's built-in USB 2 hub**: a keyboard with its own hub, plugged into an external hub. Deeper trees print `usb: hub too deep` and are skipped. | 2026-12-13 |
| D5 | Parallels | **Keyboard and mouse also work in a Parallels VM**, in M6, at the owner's request: the same USB stack, with ECAM from ACPI MCFG (PCI-5), the firmware hand-over (USB-7) and absolute pointers (HID-7). | 2026-12-13 |
| D6 | Pointer shape | **A hand pointing with its index finger** (the owner's choice), white with a black edge; the fingertip is the point the position means. | 2026-12-13 |

## Open questions

None. Q1–Q3 became D2–D4.

## Verification tasks

- [x] V1: The Pi 4B's PCIe bring-up sequence and register offsets (from the BCM2711
  documentation and our reading of public sources). That the link comes up with our
  firmware, booted from a USB stick, which is itself behind the VL805.
- [x] V2: The inbound window settings, and the highest RAM address the VL805 can reach for
  DMA. Our pool sits low, but check it.
- [x] V3: Whether our Pi 4B revision needs the `0x0003_0058` firmware-load tag (newer
  boards) or has the VL805 firmware in its own EEPROM (early boards), and that sending it
  anyway is harmless.
- [x] V4: The slot-context fields for low/full-speed devices behind the high-speed hub (TT
  hub slot ID, TT port number, MTT). Test with a real keyboard behind the Pi's built-in hub.
- [x] V5: QEMU's `qemu-xhci` with `usb-hub`: QEMU's hub is full speed, so it doesn't
  exercise the transaction-translator path. Noted in `tests/README.md`; the Pi tests it
  (V4).
- [ ] V6: How fast polling must be for no lost keys, and whether a busy shell command (a
  long `help`) can miss a key. (The event ring should queue them.)
- [x] V7: The probe in Parallels (M5 Mac, 2026-12-13): ECAM at `0x0230_0000`, bus 0 only.
  An NEC uPD720200 xHCI (`1033:0194`) at `00:03.0` with 14 ports and BAR0 `0x1401_1000`;
  **two SuperSpeed devices on ports 1 and 2** (PORTSC `0x1203`: connected, enabled, link
  in U0), no hubs; no "USB legacy support" capability, so USB-7 has nothing to do there.
  Also on the bus: an EHCI controller (`8086:265c`), HD audio, virtio-net, virtio-gpu (the
  screen, 0009), virtio-vsock and a Parallels device (`1ab8:4000`), none of which Heniek
  uses. (Under QEMU + edk2 the probe sees `qemu-xhci` at `00:01.0` with a keyboard and a
  tablet on ports 5 and 6, both high speed.)
- [x] V8: In Parallels (`make parallels USB_DEBUG=1`, 2026-12-13): port 1 is the pointer,
  `203a:fffc`, port 2 the keyboard, `203a:fffb`; both SuperSpeed, endpoint 0 packet 512,
  interrupt endpoints of 64 bytes. The pointer has **two HID interfaces, neither boot
  protocol**: interface 0 absolute (report ID 1: 8 buttons, X and Y 0..32767, wheel,
  AC pan) and interface 1 relative (report ID 2: the same, X and Y −32767..32767). On a
  fresh start Parallels moves the absolute one; after a guest `reboot` it moves the
  relative one, and the absolute one only reports on focus changes (HID-8). The keyboard's
  interface 0 is a boot keyboard; interface 1 (report IDs 1–3: keys, media keys, system
  control) isn't used. When the window gets focus, Parallels presses Num Lock twice.

## References

- xHCI Specification 1.2 (Intel): §4.2 (initialization), §4.3 (enumeration), §4.6.5
  (Address Device), §6 (data structures).
- USB 2.0 Specification: §9 (device framework, descriptors), §11 (hubs, transaction
  translators).
- USB HID 1.11: Appendix B (boot protocol keyboard and mouse), and HID Usage Tables §10
  (keyboard usage IDs).
- PCI Firmware Specification 3.3, section 4.1.2: the ACPI MCFG table.
- Parallels forum, "Keyboard and mouse randomly not working at boot Linux ARM64": the
  xHCI at `00:03.0` and the `xhci_hcd.quirks=0x40` workaround (T6).
- PCI Express Base Specification: configuration space, BARs, ECAM. QEMU `virt` machine
  memory map (`hw/arm/virt.c`).
- Broadcom BCM2711 ARM Peripherals: PCIe, mailbox. Raspberry Pi firmware wiki: the
  `NOTIFY_XHCI_RESET` property tag.
- Linux `drivers/pci/controller/pcie-brcmstb.c` and Circle `lib/usb/` (GPL: read, don't
  copy; T2).

## Changelog

- 2026-12-13: Initial draft, following 0008's Q&A (D5, D7).
- 2026-12-13: Q&A: decided D2–D4 (US layout, hot-plug required, two hub levels).
- 2026-12-13: Recorded the Parallels probe (V7): an NEC xHCI with two SuperSpeed devices
  and no hubs. Added SuperSpeed device support (USB-8).
- 2026-12-13: Added Parallels (D5): ECAM from MCFG, keeping firmware BARs (PCI-5), the
  firmware hand-over (USB-7), absolute pointers (HID-7), and the UEFI-path test (TST-25).
- 2026-12-13: Part A implemented for Parallels and QEMU (see "Implementation notes"); the
  pointer is a pointing hand (D6). The Pi's PCIe and hubs are part B.
- 2026-12-13: First Parallels run: typing and the pointer work, but after a `reboot` the
  tablet stopped after one report. Ports are now always reset, failed reports are reported
  and recovered (USB-9), with new tests TST-26 and TST-27.
- 2026-12-13: V8 answered with a `USB_DEBUG=1` build: Parallels' pointer has an absolute
  and a relative interface, and moves the relative one after a reboot. Both are used now
  (HID-8, TST-28).
- 2026-12-13: Hubs (USB-4, TST-20): devices behind up to three hubs, hot-plug behind a hub,
  names like `port 5.1.3` (USB-6). Only the Pi's PCIe bring-up (PCI-2, PCI-3) is left.

- 2026-12-13: The Pi's PCIe bring-up (PCI-2, PCI-3, TST-34) and a fault-catching probe
  for QEMU, which has no PCIe controller. Everything in this PRD is written; the real Pi
  check (V1–V4) is pending.
- 2026-12-13: Checked on a real Pi 4 (V1–V4): two fixes on the way (31 scratchpad pages,
  and port power kept on when writing a port's register), and devices with both a
  keyboard and a pointer interface are named after both.
