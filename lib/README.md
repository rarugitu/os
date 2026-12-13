# lib/ — small helpers shared by the kernel and the shell

Heniek has no C library underneath it, so the few library functions it needs
are written here. These files are compiled into the kernel, and (from M3) a
second time into the shell, so they must not depend on anything else.

| File | What it does |
|------|--------------|
| `printf.c` / `.h` | **Start here.** A tiny `printf` engine that sends characters to any output function you give it. |
| `string.c` / `.h` | `memset`, `memcpy`, `memcmp`, `strlen`, `strcmp`. |
