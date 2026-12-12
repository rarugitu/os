# cpu/ — code that talks directly to the AArch64 CPU

This is the lowest layer of Grazie: the first instructions after power-on and
everything that needs special CPU instructions or system registers.

| File | What it does |
|------|--------------|
| `boot.S` | **Start here.** The first code that runs: parks extra cores, drops from EL2 to EL1, sets up the stack, zeroes `.bss`, installs the vectors and calls `kmain()`. |
| `vectors.S` | The exception vector table: where the CPU jumps when something unusual happens. |
| `exceptions.c` / `.h` | Turns an exception into a readable register dump. |
| `cpu.h` | `read_sysreg()` / `write_sysreg()` and other small helpers. |

How it connects: `boot.S` calls `kmain()` in [`kernel/main.c`](../kernel/main.c).
When anything goes wrong later, the CPU comes back here through `vectors.S`.
