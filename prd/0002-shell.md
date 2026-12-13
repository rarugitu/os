# 0002 — Interactive shell

- Status: Implemented (M2)
- Owner: @rarugitu
- Milestone: M2 (Shell)
- Last updated: 2026-12-13

## Summary

A built-in, single-threaded shell. It reads a line from the console, splits it
into arguments, and runs one of a fixed set of built-in commands. It is the only
"program" Heniek runs.

In M2 the shell runs inside the kernel at EL1. In M3 (0005) it moves to user space (EL0)
with no behaviour change except `peek` (see SHU-1 to SHU-4 in 0005). To make
that move cheap, write it as a user program from day one (next section).

## Designed for the move to user mode

- The shell lives in `user/`, not `kernel/`.
- It uses only a tiny interface (`con_read`, `con_write`, `sys_uptime`, `sys_info`, `sys_power`).
  In M2 these are plain function calls into the kernel. In M3 they become `svc` system-call wrappers
  with the same signatures.
- It never touches registers, `kprintf` or kernel globals directly.

## Goals

- A usable prompt over a serial terminal (QEMU `-nographic`, `screen`, `picocom`, `minicom`).
- A handful of commands that are useful for exploring the machine.
- Commands are trivial to add: one function plus one table entry.

## Non-goals

- Pipes, redirection, variables, scripting, quoting rules beyond whitespace splitting
- History, tab completion, cursor movement (arrow keys)
- Running external programs (there is no filesystem or loader)

## User experience

```
Heniek 1a2b3c4 (EL1, timer 62500000 Hz)
Type 'help' for commands.
> help
help             list commands
echo ARGS...     print arguments
uptime           seconds since boot
info             CPU and system info
peek ADDR [N]    hexdump N bytes (default 64) at ADDR
reboot           reset the machine
poweroff         power off the machine
> uptime
3.141 s
> peek 0x40080000 16
40080000: d53800a0 92401c00 b4000060 d503205f  ..8...@.`..._ ..
> frobnicate
unknown command: frobnicate
>
```

## Requirements

### Line editor

| ID | Pri | Requirement |
|----|-----|-------------|
| SH-1 | P0 | Prompt is `"> "`. |
| SH-2 | P0 | Characters are echoed as they are typed. Both `\r` and `\n` end the line (and `\r\n` counts as one line ending). |
| SH-3 | P0 | Backspace (`0x08`) and DEL (`0x7f`) erase the previous character, both in the buffer and on screen (`"\b \b"`). They do nothing on an empty line. |
| SH-4 | P0 | The line buffer holds 128 bytes. Extra input is dropped and rings the bell (`0x07`). |
| SH-5 | P1 | `Ctrl-C` (`0x03`) discards the current line and prints a new prompt. |
| SH-6 | P1 | `Ctrl-U` (`0x15`) clears the current line. |
| SH-7 | P1 | Non-printable bytes other than those above are ignored. ANSI escape sequences (`ESC [ …`) are swallowed, not echoed. |

### Parsing & dispatch

| ID | Pri | Requirement |
|----|-----|-------------|
| SH-10 | P0 | Split the line on spaces and tabs into at most 8 arguments (`argc`/`argv`). |
| SH-11 | P0 | Commands live in a static table `{name, usage, help, fn(int argc, char **argv)}`. |
| SH-12 | P0 | Empty lines print a new prompt without an error. |
| SH-13 | P0 | An unknown command prints `unknown command: <name>`. |
| SH-14 | P0 | Wrong arguments print `usage: <usage>` for that command. |
| SH-15 | P0 | Number parsing accepts decimal and `0x`-prefixed hex, and rejects anything else with an error. |

### Built-in commands

| ID | Pri | Command | Behaviour |
|----|-----|---------|-----------|
| SH-20 | P0 | `help` | Lists every command with its usage and a one-line description, in table order. |
| SH-21 | P0 | `echo ARGS...` | Prints its arguments separated by single spaces. |
| SH-22 | P0 | `uptime` | Prints the time since boot as `S.mmm s`, from `CNTPCT_EL0` and `CNTFRQ_EL0` (boot counter value saved in `kmain`). No interrupts needed. |
| SH-23 | P1 | `info` | Prints `MIDR_EL1` (implementer and part number decoded for Cortex-A53/A72/A76), current EL, timer frequency, kernel load address and image size. |
| SH-24 | P1 | `peek ADDR [N]` | Hexdumps `N` bytes (default 64, max 4096) as 32-bit words plus ASCII. `ADDR` must be 4-byte aligned (MMU off ⇒ strict alignment). |
| ~~SH-25~~ | — | ~~`poke ADDR VAL`~~ | **Dropped** (D1). The ID is not reused. |
| SH-26 | P1 | `reboot` | PSCI `SYSTEM_RESET` (`0x8400_0009`). Falls back to `panic` if the call returns. |
| SH-27 | P1 | `poweroff` | PSCI `SYSTEM_OFF` (`0x8400_0008`). QEMU must exit, so the automated tests can end cleanly. |

## Acceptance criteria

1. The scripted session in 0003 (`make test`) passes. It covers every P0 and P1 requirement above.
2. Typing `abc`, then pressing backspace twice, then `d` and Enter runs the command `ad`.
3. Pasting 300 characters doesn't crash the shell or corrupt memory, and the next prompt works.
4. `poweroff` makes `qemu-system-aarch64` exit with status 0.
5. The flat binary is ≤ 16 KiB at the end of M2.

## Technical notes

- **Where PSCI calls go:** on QEMU `virt` without EL2/EL3 emulation, QEMU
  implements PSCI and expects the `hvc` instruction. With `virtualization=on` it expects `smc`.
  The board layer chooses which instruction to use (`board_psci_call`). On the
  Raspberry Pi there is no PSCI by default, so reboot and poweroff go through the board layer instead (see 0004).
- **`peek` and faults:** reading a hole in the memory map raises a synchronous data abort,
  which hits the EXC-3 dump and halts. That is acceptable for v1. Recovering
  from it (returning to the prompt) is a possible P2 later.
- **Size discipline:** the help strings are probably the largest single item in `.rodata`.
  Keep them short.
- **Source layout:** `user/shell.c` (editor, parser, dispatch), `user/commands.c` (commands). See 0006.
- **Adding a command is the first exercise for learners,** so `commands.c` opens with a
  comment that walks through adding one (write the function, add a table row, add a test case).
  In M2 these are linked into the kernel; in M3 they become the EL0 program.

## Decisions

| # | Question | Decision | Date |
|---|----------|----------|------|
| D1 | Keep `poke` in M2? | **Dropped entirely.** M3 would remove it anyway, and the `fault` command (0005 SHU-4) covers "crash the machine on purpose" demos. | 2026-12-13 |
| D2 | Are a 128-byte line and 8 arguments enough? | **Yes**, keep both limits. | 2026-12-13 |

## Open questions

None at the moment.

## Changelog

- 2026-12-13: Initial draft.
- 2026-12-13: The shell is written as a future user program (`user/`, a narrow call interface) ahead of the M3 move to EL0. `poke` is removed in M3.
- 2026-12-13: Decided D1–D2. `poke` is dropped entirely.
- 2026-12-13: Implemented in M2. Extra details: `user/print.c` buffers `printf` output (64 bytes) before `sys_write`, more than 8 words prints `too many arguments`, `info` reports the kernel's memory footprint, and the system-call contract lives in `kernel/syscall_abi.h`. `tests/shell.txt` covers every P0/P1 requirement.
