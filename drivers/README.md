# drivers/ — device drivers

A driver is the code that knows how to operate one kind of device.

| File | What it does |
|------|--------------|
| `uart.c` / `.h` | **Start here.** The PL011 serial port: sending and receiving bytes. Every character you see or type goes through it. |
| `watchdog.c` / `.h` | The Raspberry Pi's watchdog timer, used to reboot (and halt) the board. Only built for `BOARD=rpi4`. |
| `screen.c` / `.h` | A text console on the framebuffer: the character grid, scrolling, the cursor, colours (PRD 0009). |
| `framebuffer.c` / `.h` | Finds the screen's memory: from the Pi's GPU (mailbox), or from the EFI loader's boot info record. |
| `mailbox.c` / `.h` | Sends property messages to the Raspberry Pi's GPU firmware, with the cache care that needs. Only built for `BOARD=rpi4`. |

Drivers take their addresses from the board (`board/<name>.h`), so the same
driver works on every machine that has the same device.
