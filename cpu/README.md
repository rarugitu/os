# cpu/ — code that talks directly to the AArch64 CPU

This is the lowest layer of Heniek: the first instructions after power-on and
everything that needs special CPU instructions or system registers.

| File | What it does |
|------|--------------|
| `boot.S` | **Start here.** The first code that runs: parks extra cores (with `wfi`), drops from EL2 to EL1, sets up the stack, zeroes `.bss`, installs the vectors and calls `kmain()`. |
| `vectors.S` | The exception vector table: where the CPU jumps when something unusual happens. |
| `exceptions.c` / `.h` | Sends user-program exceptions to the system calls or the fault handler; turns kernel exceptions into a readable register dump. |
| `mmu.c` / `.h` | Page tables and turning the MMU on: what the kernel and the shell may touch (M3). |
| `usermode.S` | Crossing between EL1 and EL0: `enter_user()`, the system-call entry (M3), and the timer interrupt's entry (M7). |
| `cpu.h` | `read_sysreg()` / `write_sysreg()` and other small helpers. |

How it connects: `boot.S` calls `kmain()` in [`kernel/main.c`](../kernel/main.c).
When anything goes wrong later, or the shell makes a system call, the CPU
comes back here through `vectors.S`.
