# user/ — the shell

The shell is the program you talk to after Heniek boots. It reads what you
type, splits it into words and runs a built-in command.

| File | What it does |
|------|--------------|
| `shell.c` | **Start here.** The main loop and the line editor (echo, Backspace, Ctrl-C, ...). |
| `commands.c` | The commands: `help`, `echo`, `uptime`, `info`, `peek`, `fault`, `mouse`, `spin`, `reboot`, `poweroff`. Starts with an exercise: add your own. |
| `print.c` | `printf()` for the shell, sending text through `sys_write()`. |
| `shell.h` | What the shell's files share. |
| `syscalls.h` | The only way the shell talks to the kernel. |

The shell is a separate program. It's linked on its own by `user.ld`, runs
at EL0 (the CPU's unprivileged level), and can't see kernel memory or
devices. Everything it needs, it asks the kernel for through the system
calls in `syscalls.h`.

| File | What it does |
|------|--------------|
| `start.S` | The program's entry point: calls `shell_main()`, then `exit`. |
| `syscalls.S` | The system-call stubs: `mov x8, #N; svc #0; ret`. |
| `user.ld` | Where the program goes in memory (the user block). |
