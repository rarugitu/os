# kernel/ — the kernel's own logic

This is the part of Heniek that doesn't care which CPU registers or which
board it's running on: the order things start in, printing, and what to do
when something goes wrong.

| File | What it does |
|------|--------------|
| `main.c` | **Start here.** `kmain()`, the first C function, called by `cpu/boot.S`. |
| `kernel.h` | Things the whole kernel uses: `kprintf()`, `panic()`, boot facts. |
| `console.c` | `kprintf()` and `console_putc()`: every character goes to the serial port and the screen. Input comes from either the serial port or a USB keyboard (`console_getc()`). |
| `boot_info.c` | Checks and keeps the record the EFI loader passes in `x0` (the screen, PCIe). |
| `panic.c` | `panic()`: report an impossible situation and halt. |
| `user_loader.c` | Copies the shell into user memory, starts it at EL0, restarts it after a fault or exit. |
| `user_image.S` | Embeds the separately built shell (`user.bin`) in the kernel image. |
| `syscall.c` | Carries out the shell's system calls. |
| `syscall_abi.h` | The system-call contract: numbers, error codes, `struct system_info`, `struct mouse_state`. |
| `uaccess.c` | Checks and copies user memory: the kernel never trusts a user pointer. |
| `user.h` | The functions above, for the rest of the kernel. |
