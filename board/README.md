# board/ — everything that differs between machines

Grazie runs on QEMU's `virt` machine and (from M4) on a Raspberry Pi 4. They
have the same kind of CPU but put their devices at different addresses and
reboot in different ways. All of those differences live here, behind the
interface in `board.h`, so no other file needs `#ifdef`s for a particular board.

| File | What it does |
|------|--------------|
| `board.h` | **Start here.** The interface every board implements. |
| `qemu-virt.h` | Addresses and clock speeds of QEMU's `virt` machine. |
| `qemu-virt.c` | Starts the UART; powers off and resets through PSCI firmware calls. |

The Makefile picks the board with `make BOARD=<name>` (default `qemu-virt`).
Only `board/*.h` files may contain raw hardware addresses (PRD 0006 COM-4).
