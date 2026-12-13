# kernel/ — the kernel's own logic

This is the part of Grazie that doesn't care which CPU registers or which
board it's running on: the order things start in, printing, and what to do
when something goes wrong.

| File | What it does |
|------|--------------|
| `main.c` | **Start here.** `kmain()`, the first C function, called by `cpu/boot.S`. |
| `kernel.h` | Things the whole kernel uses: `kprintf()`, `panic()`, boot facts. |
| `console.c` | `kprintf()`: formatted printing to the serial console. |
| `panic.c` | `panic()`: report an impossible situation and halt. |
