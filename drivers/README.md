# drivers/ — device drivers

A driver is the code that knows how to operate one kind of device.

| File | What it does |
|------|--------------|
| `uart.c` / `.h` | **Start here.** The PL011 serial port: sending and receiving bytes. Every character you see or type goes through it. |
| `watchdog.c` / `.h` | The Raspberry Pi's watchdog timer, used to reboot (and halt) the board. Only built for `BOARD=rpi4`. |
| `screen.c` / `.h` | A text console on the framebuffer: the character grid, scrolling, the cursor, colours (PRD 0009). |
| `framebuffer.c` / `.h` | Finds the screen's memory: from the Pi's GPU (mailbox), or from the EFI loader's boot info record. |
| `mailbox.c` / `.h` | Sends property messages to the Raspberry Pi's GPU firmware, with the cache care that needs. Only built for `BOARD=rpi4`. |
| `pci.c` / `.h` | Finds a device on PCI Express by its class (here: the USB controller), and switches on its registers (PRD 0010). |
| `xhci.c` / `.h` | The USB 3 controller: its registers, and the rings of commands, transfers and events it shares with us in memory. |
| `usb.c` / `.h` | USB devices: notices them come and go, asks who they are (descriptors), and sets up keyboards, mice and the hubs between them. Read after `xhci.c`. |
| `hid.c` / `.h` | Keyboards, mice and tablets: turns their reports into typed characters and a pointer position (a hand on the screen). |
| `timer.h` | The CPU's own timer as an alarm clock: "interrupt me in N microseconds" (PRD 0011). |
| `gic.c` / `.h` | The interrupt controller (GICv2 or GICv3): lets exactly one interrupt through, the timer's, so the CPU can sleep until it (PRD 0011). |

Drivers take their addresses from the board (`board/<name>.h`), so the same
driver works on every machine that has the same device.

A suggested reading order for USB, from the bottom up: `pci.c` (where is the
controller?), `xhci.c` (how do we talk to it?), `usb.c` (how does a device
introduce itself?), `hid.c` (what does a key press look like?).
