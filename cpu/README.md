# cpu/ — code that talks directly to the AArch64 CPU

This is the lowest layer of Heniek: the first instructions after power-on and
everything that needs special CPU instructions or system registers. The few
parts that must be assembly are written inside the Rust files, in
`global_asm!` blocks, right next to the Rust code that works with them.

| File | What it does |
|------|--------------|
| `boot.rs` | **Start here.** The first code that runs (assembly): parks extra cores (with `wfi`), drops from EL2 to EL1, sets up the stack, zeroes `.bss`, installs the vectors and calls `kmain()`. |
| `vectors.rs` | The exception vector table (assembly): where the CPU jumps when something unusual happens. Also `probe_read32()`, a read that may fail safely. |
| `exceptions.rs` | Sends user-program exceptions to the system calls or the fault handler; turns kernel exceptions into a readable register dump. |
| `mmu.rs` | Page tables and turning the MMU on: what the kernel and the shell may touch (M3). |
| `usermode.rs` | Crossing between EL1 and EL0 (assembly): `enter_user()`, the system-call entry (M3), and the timer interrupt's entry (M7). |
| `mod.rs` | The list of the files above, `read_sysreg!` / `write_sysreg!`, and other small helpers. |

How it connects: `boot.rs` calls `kmain()` in [`kernel/main.rs`](../kernel/main.rs).
When anything goes wrong later, or the shell makes a system call, the CPU
comes back here through `vectors.rs`.
