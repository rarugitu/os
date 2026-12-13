# kernel/ — the kernel's own logic

This is the part of Heniek that doesn't care which CPU registers or which
board it's running on: the order things start in, printing, and what to do
when something goes wrong.

| File | What it does |
|------|--------------|
| `main.rs` | **Start here.** The kernel's root file: the list of all its modules (`mod ...`), and `kmain()`, the first Rust function, called by `cpu/boot.rs`. |
| `console.rs` | `kprint!` and `putc()`: every character goes to the serial port and the screen. Input comes from either the serial port or a USB keyboard (`getc()`, which sleeps between checks). |
| `idle.rs` | Sleeping while waiting (`cpu_idle()`), and the 1 ms tick that lets Ctrl+C stop a runaway program (M7). |
| `boot_info.rs` | Checks and keeps the record the EFI loader passes at boot (the screen, PCIe, the GIC). |
| `panic.rs` | What a Rust `panic!` does in the kernel: report the impossible situation and halt. |
| `user_loader.rs` | Embeds the separately built shell (`include_bytes!`), copies it into user memory, starts it at EL0, restarts it after a fault or exit. |
| `syscall.rs` | Carries out the shell's system calls. |
| `syscall_abi.rs` | The system-call contract: numbers, error codes, `SystemInfo`, `MouseState`. The shell compiles this same file. |
| `uaccess.rs` | Checks and copies user memory: the kernel never trusts a user pointer. |
