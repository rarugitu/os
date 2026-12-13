# 0010 — USB keyboard and mouse

- Status: Draft
- Owner: @rarugitu
- Milestone: M6 (Stick, Screen and USB), after 0009 (HDMI console)
- Last updated: 2026-12-13

## Summary

Let you use a Raspberry Pi 4 running Grazie with just a **USB keyboard** and an HDMI
screen: no serial adapter needed. A **USB mouse** moves a pointer on the screen, and a new
`mouse` shell command shows its position and buttons live (0008 D5).

This is the biggest step since the MMU. On the Pi 4, the USB-A ports aren't connected to
the main chip. They hang off a **VL805 USB 3 controller** on the Pi's **PCI Express** bus,
and on the way to the ports there's also a USB 2 **hub** chip. So to read one key press,
Grazie needs five layers, each a small driver with one job:

```
keyboard / mouse          HID "boot protocol": 8-byte key reports, 3-byte mouse reports
   └─ USB hub             the Pi's built-in USB 2 hub (and hubs inside keyboards)
        └─ USB core       enumeration: give the device an address, read its descriptors
             └─ xHCI      the USB 3 controller: rings of commands and transfers in RAM
                  └─ PCIe the bus the controller sits on: config space, a memory window
```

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
- A USB problem never stops the boot: Grazie reports it and carries on.

## Non-goals

- USB storage, network, audio, or any device class other than boot-protocol keyboards and
  mice. Report-protocol HID parsing (gaming mice, media keys) is out too.
- Interrupts (MSI), and USB 3 SuperSpeed devices other than hubs passing USB 2 through.
- The USB-C port (it's a different controller, DWC2, used for power).
- Keyboard layouts other than US ANSI (D2); Unicode characters.
- Mouse support in user programs beyond the `mouse` command's system call.
- USB on Parallels. Its VM has a USB controller too, but M6 targets the Pi.

## How the pieces fit on a Pi 4B

| Layer | On a Pi 4B | Under QEMU `virt` (CI) |
|-------|------------|------------------------|
| PCIe host | Broadcom STB PCIe controller at `0xFD50_0000`. It needs a reset and link training, and its config space is reached through an index/data register pair. | Standard ECAM: config space is plain memory, no bring-up needed. |
| Memory window | CPU `0x6_0000_0000` → PCI `0xF800_0000` (outbound). PCI addresses 0–3 GiB → RAM (inbound, for DMA). | CPU `0x1000_0000–0x3EFE_FFFF`, identity-mapped. |
| USB controller | VL805 (PCI ID `1106:3483`) on bus 1. On newer boards the GPU loads its firmware when told, through the mailbox (tag `0x0003_0058`). | `qemu-xhci`. |
| First hub | VIA VL817-style USB 2 hub on the VL805's USB 2 root port: every keyboard and mouse sits behind it. | `-device usb-hub`, optional per test. |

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
- **Mouse pointer:** a 12×19 arrow drawn over the text. The screen saves the pixels under
  it and puts them back when it moves. Text drawing hides it while it draws.
- **The `mouse` command** uses a new system call, `SYSCALL_MOUSE` (6). It fills a user
  struct `{x, y, buttons, key_waiting}`, checked by `uaccess`. The command prints a line
  whenever the state changes, and stops when a key is waiting.

## Requirements

### PCIe

| ID | Priority | Requirement |
|----|----------|-------------|
| PCI-1 | P0 | `drivers/pci.c` finds the xHCI controller (class `0x0C0330`) on bus 0/1. It assigns BAR0 an address in the board's memory window, and enables memory access and bus mastering. |
| PCI-2 | P0 | `board/rpi4-pcie.c` brings up the Pi 4's PCIe host: resets, waits for the link (with a timeout), and sets the outbound and inbound windows. It reaches config space through the index/data registers. A failed link prints `pcie: no link` and skips USB. |
| PCI-3 | P0 | After the link is up, the Pi tells the GPU firmware to load the VL805's firmware (mailbox tag `0x0003_0058`, with the device's bus/device/function), and waits for it. |
| PCI-4 | P0 | QEMU `virt` uses ECAM at its fixed address, so the same `pci.c` and `xhci.c` run in CI. |

### xHCI and USB

| ID | Priority | Requirement |
|----|----------|-------------|
| USB-1 | P0 | `drivers/xhci.c`: controller reset; one command ring, one event ring (one segment); the device context array; scratchpad buffers if the controller asks. Every wait has a timeout. |
| USB-2 | P0 | Port handling: detect connect, reset the port, read the speed. Then Enable Slot, Address Device (with route string and hub/TT fields for devices behind hubs), and read the device descriptor. |
| USB-3 | P0 | Read the configuration descriptor (bounded, length-checked: a broken device can't make the kernel read past the buffer). Find a HID boot interface (class 3, subclass 1, protocol 1 keyboard / 2 mouse) or a hub (class 9). Set Configuration and configure its interrupt-IN endpoint. |
| USB-4 | P0 | `drivers/usb_hub.c`: hub descriptor, port power, port reset, and port status for its downstream ports. Hubs nest up to two levels below the Pi's built-in hub (D4). Each hub's status endpoint is polled, so port changes behind it are noticed (USB-5). |
| USB-5 | P0 | Hot-plug (D3): devices connected or removed after boot are noticed on the next poll. A removed keyboard or mouse frees its slot. |
| USB-6 | P0 | Boot messages, one line per device: `usb: keyboard on port 2 (via hub 1)`, `usb: mouse on port 3`, `usb: unsupported device 0x0781:0x5581 (class 8) on port 1`. |

### Keyboard and mouse

| ID | Priority | Requirement |
|----|----------|-------------|
| HID-1 | P0 | Keyboards: SET_PROTOCOL (boot) and SET_IDLE. 8-byte reports become characters: letters, digits, symbols, Shift, Caps Lock, Enter, Backspace, Tab, Escape, and Ctrl+letter as control codes. Arrow keys become `ESC [ A`–`D`, as from a serial terminal. |
| HID-2 | P1 | Auto-repeat in software: after 500 ms held, repeat 30 times a second, timed with the system timer. |
| HID-3 | P0 | Mice: boot-protocol reports (buttons, dx, dy) move a pointer kept inside the screen. Its position starts at the screen's centre. |
| HID-4 | P0 | The pointer is drawn on the screen (0009) and never damages text: the pixels under it are saved and restored. |
| HID-5 | P0 | `SYSCALL_MOUSE` (6) and the `mouse` command: prints `x=… y=… buttons=L-R` on each change and returns on any key. With no mouse, it prints `no mouse` and returns. |
| HID-6 | P0 | `kernel/console.c` input: the UART first, then the USB keyboard. Both always work. |

### Testing

| ID | Priority | Requirement |
|----|----------|-------------|
| TST-18 | P0 | `tests/run.py` gets a step `! <monitor command>`, which sends a line to the QEMU monitor (`sendkey`, `mouse_move`, `mouse_button`) over a Unix socket. |
| TST-19 | P0 | `tests/usb.txt` (QEMU `virt` with `qemu-xhci`, `usb-kbd`, `usb-mouse`): checks the boot messages. Types `echo hi` and Enter with `sendkey`, and expects `hi`. Runs `mouse`, moves and clicks with the monitor, and expects the reported changes. |
| TST-20 | P0 | `tests/usb_hub.txt`: the same keyboard behind `usb-hub` nested three deep under QEMU: one hub standing in for the Pi's built-in hub, plus the two levels below it (D4). |
| TST-23 | P0 | `tests/usb_hotplug.txt`: QEMU's monitor adds and removes devices while the shell runs (`device_add usb-kbd,id=k2`, `device_del k2`, and the same for a mouse and a hub with a keyboard). Grazie prints the attach and detach messages, and typing works on the new keyboard. |
| TST-21 | P1 | `tests/usb_none.txt`: `qemu-xhci` with no devices, and also no controller at all. The shell works over serial, and the messages say so. |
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
- CI: `tests/usb.txt` and `tests/usb_hub.txt` pass on both toolchains, and every earlier
  test still passes.
- `make size`, `make loc` and `make lint` pass within M6's 64 KiB / 5,500 lines (0008 D6).

## Technical notes

- **T1, size estimate:** PCIe core + ECAM ~150 lines, Pi 4 PCIe bring-up ~250, xHCI ~1,100,
  USB core ~300, hubs ~200, HID + US keymap ~250, pointer + syscall + command ~120. That's
  about 2,400 lines, which together with 0009's ~450 fits 5,500.
- **T2, no copying from GPL code:** the Linux drivers (`pcie-brcmstb.c`, `xhci-*`), and
  Circle's bare-metal Pi 4 USB stack, are good references for register sequences. But
  they're GPL, so Grazie's MIT code is written from the specs and our own reading, not
  copied. Every magic number gets a comment naming its source.
- **T3, DMA addresses:** with the inbound window mapping PCI address 0 to RAM address 0, the
  addresses the controller uses are the same as Grazie's physical addresses (V2). QEMU
  `virt` is identity-mapped.
- **T4, page tables:** the Pi's outbound window at `0x6_0000_0000` is above 4 GiB. Grazie's
  39-bit address space covers it with one extra 2 MiB device block. On QEMU, the window sits
  in the existing low device area, which gets wider.
- **T5, QEMU monitor:** tests currently run QEMU with `-monitor none`. USB and screen tests
  use `-monitor unix:<socket>,server,nowait`. The runner opens it only when a case file
  has `!` or `?` steps.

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

## Open questions

None. Q1–Q3 became D2–D4.

## Verification tasks

- [ ] V1: The Pi 4B's PCIe bring-up sequence and register offsets (from the BCM2711
  documentation and our reading of public sources). That the link comes up with our
  firmware, booted from a USB stick, which is itself behind the VL805.
- [ ] V2: The inbound window settings, and the highest RAM address the VL805 can reach for
  DMA. Our pool sits low, but check it.
- [ ] V3: Whether our Pi 4B revision needs the `0x0003_0058` firmware-load tag (newer
  boards) or has the VL805 firmware in its own EEPROM (early boards), and that sending it
  anyway is harmless.
- [ ] V4: The slot-context fields for low/full-speed devices behind the high-speed hub (TT
  hub slot ID, TT port number, MTT). Test with a real keyboard behind the Pi's built-in hub.
- [ ] V5: QEMU's `qemu-xhci` with `usb-hub`: QEMU's hub is full-speed, so it doesn't
  exercise the transaction-translator path. Note that in the tests' README.
- [ ] V6: How fast polling must be for no lost keys, and whether a busy shell command (a
  long `help`) can miss a key. (The event ring should queue them.)

## References

- xHCI Specification 1.2 (Intel): §4.2 (initialization), §4.3 (enumeration), §4.6.5
  (Address Device), §6 (data structures).
- USB 2.0 Specification: §9 (device framework, descriptors), §11 (hubs, transaction
  translators).
- USB HID 1.11: Appendix B (boot protocol keyboard and mouse), and HID Usage Tables §10
  (keyboard usage IDs).
- PCI Express Base Specification: configuration space, BARs, ECAM. QEMU `virt` machine
  memory map (`hw/arm/virt.c`).
- Broadcom BCM2711 ARM Peripherals: PCIe, mailbox. Raspberry Pi firmware wiki: the
  `NOTIFY_XHCI_RESET` property tag.
- Linux `drivers/pci/controller/pcie-brcmstb.c` and Circle `lib/usb/` (GPL: read, don't
  copy; T2).

## Changelog

- 2026-12-13: Initial draft, following 0008's Q&A (D5, D7).
- 2026-12-13: Q&A: decided D2–D4 (US layout, hot-plug required, two hub levels).
