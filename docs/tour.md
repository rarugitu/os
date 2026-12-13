# A guided tour of Grazie

This tour follows Grazie from the moment the machine starts until something
appears on your screen. Read it next to the code: every step names the file
and the function to open. You don't need to know ARM assembly or operating
systems already; new words are explained when they first appear.

Each milestone adds a chapter.

---

## Chapter 1 (M1): from power-on to "Hello"

### 1. Someone loads us into memory

Grazie doesn't start itself. On QEMU, the `-kernel` option reads our
`kernel.elf` file and copies it into the emulated RAM at address
`0x4008_0000`. That address is chosen in [`linker.ld`](../linker.ld)
(`KERNEL_BASE`, passed in by the Makefile). Then QEMU points the CPU at our
first instruction, `_start`, and lets it run.

At that moment almost nothing is ready: there's no stack for C functions to
use, and global variables contain whatever happened to be in memory.

### 2. The first instructions: [`cpu/boot.S`](../cpu/boot.S)

`_start` is written in assembly because C can't run yet. It does seven small things:

1. **Park the other cores.** Each core reads its number from `MPIDR_EL1`.
   Everyone except core 0 goes to sleep in a `wfe` loop. Grazie uses one core.
2. **Get to EL1.** ARM CPUs have privilege levels called *Exception Levels*.
   EL1 is where an operating-system kernel belongs. QEMU starts us there,
   but a Raspberry Pi starts us one level higher, at EL2 (the hypervisor
   level), so `boot.S` configures EL1 and "returns" into it with `eret`. You
   can watch this happen: `make test` boots once with
   `-M virt,virtualization=on`, which starts at EL2, and Grazie prints
   `(started at EL2, dropped to EL1)`.
3. **Put the CPU into a known state** by writing `SCTLR_EL1`: MMU off, caches off.
4. **Set up the stack.** C keeps local variables and return addresses on a
   stack. We point `sp` at the top of a 16 KiB area the linker reserved.
5. **Zero `.bss`.** C promises that globals without an initial value start
   at zero. Nobody else will do it, so we do.
6. **Install the exception vectors** by writing their address to `VBAR_EL1`
   (see step 5 below).
7. **Call `kmain()`.** From here on, it's C.

### 3. `kmain()`: [`kernel/main.c`](../kernel/main.c)

`kmain()` remembers two facts (the level we booted at, and the timer value
at boot), then calls `board_init()` in
[`board/qemu-virt.c`](../board/qemu-virt.c). That starts the serial port.

### 4. Printing: UART → `kprintf()`

The serial port is a *UART*, driven by [`drivers/uart.c`](../drivers/uart.c).
Its registers appear at fixed memory addresses ("memory-mapped I/O"): writing
a byte to the data register at `0x0900_0000` sends it to your terminal. The
driver waits until there's room, then writes; that's all.

On top of that, [`kernel/console.c`](../kernel/console.c) provides
`kprintf()`, which hands each character produced by the small formatter in
[`lib/printf.c`](../lib/printf.c) to the UART. That's how the banner appears:

```
Grazie 1a2b3c4 (EL1, timer 62500000 Hz)
```

The timer frequency comes from the `CNTFRQ_EL0` register: the system counter
ticks 62.5 million times per second on QEMU.

### 5. When something goes wrong: [`cpu/vectors.S`](../cpu/vectors.S)

If an instruction fails (it reads an address where nothing exists, or it's
a breakpoint), the CPU stops and jumps into the *vector table*. That's a
2 KiB block of code with 16 fixed slots, one for each kind of event. Grazie's
slots all do the same thing:

1. switch to a separate small *panic stack* (in case the normal stack is
   what's broken),
2. save all 31 registers into a `struct trap_frame`,
3. call `exception_panic()` in [`cpu/exceptions.c`](../cpu/exceptions.c),
   which prints them and halts.

Try it yourself:

```sh
make run KERNEL_TEST=brk     # runs a breakpoint instruction (brk) on purpose
make run KERNEL_TEST=abort   # reads an address past the end of RAM
```

and read the dump: `EC` says *what* happened, `ELR_EL1` *where* (look the
address up with `llvm-addr2line -e build/qemu-virt-test-brk/kernel.elf <ELR>`),
and `FAR_EL1` *which address* a bad memory access tried to use.

### 6. Goodbye

M1 has nothing else to do, so `kmain()` asks the "firmware" to switch the
machine off. On QEMU that's a *PSCI* call (`hvc #0` with function number
`SYSTEM_OFF` in `x0`), which QEMU answers by exiting. The automated tests
check that it exits cleanly.

**What you've seen in M1:** how an ARM CPU starts, exception levels, the
stack and `.bss`, memory-mapped device registers, a vector table, and a
firmware call.

---

## Chapter 2 (M2): a shell to talk to

After the banner, `kmain()` no longer powers off. It calls `shell_main()` in
[`user/shell.c`](../user/shell.c), which never returns:

```
> help
help             list commands
echo ARGS...     print the arguments
...
```

### 1. Reading a line is our job

On a normal computer, the terminal driver collects what you type and hands
the program a finished line. Grazie has no terminal driver, so the shell
receives **every key as a raw byte** and does it all itself, in `read_line()`:

| You press | The byte | What the shell does |
|-----------|----------|---------------------|
| a letter | `'a'` (0x61) | stores it and **echoes** it back, otherwise you'd see nothing |
| Backspace | `0x7f` (or `0x08`) | forgets the last character and prints `"\b \b"`: back, space, back |
| Enter | `'\r'` | ends the line |
| Ctrl-C | `0x03` | throws the line away |
| an arrow key | `ESC [ A` | three bytes; we read and ignore all of them |

### 2. From a line to a command

`split_into_words()` cuts the line at spaces *in place*: it writes a `'\0'`
after each word and remembers where each word starts, giving the familiar
`argc`/`argv` pair. `find_command()` looks the first word up in the table at
the bottom of [`user/commands.c`](../user/commands.c), and the shell calls
that command's function.

### 3. Asking the kernel for help

The shell never touches the UART or reads CPU registers itself. It calls a
few functions declared in [`user/syscalls.h`](../user/syscalls.h):
`sys_write`, `sys_read`, `sys_uptime`, `sys_info` and `sys_power`. Right now
they're ordinary functions in [`kernel/syscall.c`](../kernel/syscall.c). That
seems like an unnecessary detour, but it's deliberate. In the next milestone
the shell becomes a separate, unprivileged program, and only these five calls
have to change.

### 4. Some commands worth reading

- **`uptime`** reads the system counter (`CNTPCT_EL0`) and turns ticks into
  nanoseconds without overflowing 64 bits (see `sys_uptime()`).
- **`info`** decodes `MIDR_EL1`, the register that says which CPU this is.
- **`peek 0x40080000`** shows the first bytes of Grazie itself. `d53800a1`
  is the machine code for `mrs x1, mpidr_el1`, the first instruction in
  `cpu/boot.S`!

**Try it:** the top of `user/commands.c` walks you through adding your own
command.

**What you've seen in M2:** polled input, echo and line editing, parsing
into `argc`/`argv`, a command table, reading system registers, and a narrow
interface between the shell and the kernel.
