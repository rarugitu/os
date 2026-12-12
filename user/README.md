# user/ — the shell

The shell is the program you talk to after Grazie boots. It reads what you
type, splits it into words and runs a built-in command.

| File | What it does |
|------|--------------|
| `shell.c` | **Start here.** The main loop and the line editor (echo, Backspace, Ctrl-C, ...). |
| `commands.c` | The commands: `help`, `echo`, `uptime`, `info`, `peek`, `reboot`, `poweroff`. Starts with an exercise: add your own. |
| `print.c` | `printf()` for the shell, sending text through `sys_write()`. |
| `shell.h` | What the shell's files share. |
| `syscalls.h` | The only way the shell talks to the kernel. |

The shell never touches hardware or kernel variables. Everything goes through
the few functions in `syscalls.h`. In M2 those are plain function calls into
the kernel. In M3 the same shell runs as a separate, unprivileged user
program, and those calls become real system calls.
