# drivers/ — device drivers

A driver is the code that knows how to operate one kind of device.

| File | What it does |
|------|--------------|
| `uart.rs` | **Start here.** The PL011 serial port: sending and receiving bytes. Every character you see or type goes through it. |
| `watchdog.rs` | The Raspberry Pi's watchdog timer, used to reboot (and halt) the board. Only built for `BOARD=rpi4` (`#[cfg(board = "rpi4")]` in `mod.rs`). |
| `screen.rs` | A text console on the framebuffer: the character grid, scrolling, the cursor, colours (PRD 0009). |
| `framebuffer.rs` | Finds the screen's memory: from the Pi's GPU (mailbox), or from the EFI loader's boot info record. |
| `mailbox.rs` | Sends property messages to the Raspberry Pi's GPU firmware, with the cache care that needs. Only built for `BOARD=rpi4` (`#[cfg(board = "rpi4")]` in `mod.rs`). |
| `pci.rs` | Finds a device on PCI Express by its class (here: the USB controller), and switches on its registers (PRD 0010). |
| `xhci.rs` | The USB 3 controller: its registers, and the rings of commands, transfers and events it shares with us in memory. |
| `usb.rs` | USB devices: notices them come and go, asks who they are (descriptors), and sets up keyboards, mice and the hubs between them. Read after `xhci.rs`. |
| `hid.rs` | Keyboards, mice and tablets: turns their reports into typed characters and a pointer position (a hand on the screen). |
| `timer.rs` | The CPU's own timer as an alarm clock: "interrupt me in N microseconds" (PRD 0011). |
| `mod.rs` | The list of the drivers, and which are built for which board. |
| `gic.rs` | The interrupt controller (GICv2 or GICv3): lets exactly one interrupt through, the timer's, so the CPU can sleep until it (PRD 0011). |

Drivers take their addresses from the board (`board/<name>.rs`), so the same
driver works on every machine that has the same device.

A suggested reading order for USB, from the bottom up: `pci.rs` (where is the
controller?), `xhci.rs` (how do we talk to it?), `usb.rs` (how does a device
introduce itself?), `hid.rs` (what does a key press look like?).
