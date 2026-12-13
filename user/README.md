# user/ — the shell

The shell is the program you talk to after Heniek boots. It reads what you
type, splits it into words and runs a built-in command.

| File | What it does |
|------|--------------|
| `shell.rs` | **Start here.** The main loop and the line editor (echo, Backspace, Ctrl-C, ...). |
| `commands.rs` | The commands: `help`, `echo`, `uptime`, `info`, `peek`, `fault`, `mouse`, `spin`, `reboot`, `poweroff`. Starts with an exercise: add your own. |
| `print.rs` | `print!` and `println!` for the shell, sending text through the `write` system call. |
| `syscalls.rs` | The only way the shell talks to the kernel: `svc #0`. |

The shell is a separate program. It's compiled and linked on its own, runs at
EL0 (the CPU's unprivileged level), and can't see kernel memory or devices.
Everything it needs, it asks the kernel for through the system calls in
`syscalls.rs`.

| File | What it does |
|------|--------------|
| `main.rs` | The program's root file: its modules, its entry point `_user_start` (which runs the shell), and what a panic does. |
| `user.ld` | Where the program goes in memory (the user block). |
