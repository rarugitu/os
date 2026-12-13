# drivers/ — device drivers

A driver is the code that knows how to operate one kind of device.

| File | What it does |
|------|--------------|
| `uart.c` / `.h` | **Start here.** The PL011 serial port: sending and receiving bytes. Every character you see or type goes through it. |
| `watchdog.c` / `.h` | The Raspberry Pi's watchdog timer, used to reboot (and halt) the board. Only built for `BOARD=rpi4`. |

Drivers take their addresses from the board (`board/<name>.h`), so the same
driver works on every machine that has the same device.
