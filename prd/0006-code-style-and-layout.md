# 0006 — Code style, comments & repository layout

- Status: Draft
- Owner: @rarugitu
- Milestone: all (applies from the first line of code)
- Last updated: 2026-12-13

## Summary

Grazie is an **educational** project. The code is the main product, and people will
read it to learn how an operating system works. This PRD sets the rules that make that
pleasant: gentle, generous comments, one shallow and predictable directory layout,
and a guided reading order. Every other PRD inherits these rules.

## Goals

- A reader with basic C knowledge and **no prior OS or ARM experience** can follow the
  code from power-on to the shell prompt.
- Every directory and file name says what's inside. A newcomer never has to guess where something lives.
- Comments explain **why**, not only what, and point to where to read more.
- Saving bytes or lines never costs readability. Comments are free (see *Budgets and comments*).

## Non-goals

- Doxygen or other generated API docs. The comments are written for people reading the source.
- Strict formatter wars. We use one `.clang-format` and move on.

## Repository layout

**Rule: at most one level of directories below the repository root.** No `src/`,
no `include/`, no `arch/aarch64/…`. Headers live next to their `.c` files.

```
grazie/
├── README.md        Start here: what Grazie is, how to build and run it, and the reading order
├── LICENSE
├── Makefile         All build, run and test commands (one file, heavily commented)
├── linker.ld        Memory layout of the kernel image (commented section by section)
│
├── cpu/             Code that talks directly to the AArch64 CPU
│   ├── boot.S           first instructions after power-on
│   ├── vectors.S        exception vector table
│   ├── exceptions.c     what happens when something goes wrong (or a system call arrives)
│   ├── mmu.c            page tables and turning the MMU on (M3)
│   ├── usermode.S       jumping into user mode and back (M3)
│   └── cpu.h            named system-register bits and small inline helpers
├── board/           Everything that differs between machines; one file pair per board
│   ├── qemu-virt.c / .h
│   ├── rpi4.c / .h
│   ├── rpi4-config.txt      Pi firmware config (M4)
│   └── rpi4-firmware.sha256 hashes of the downloaded Pi firmware (M4)
├── drivers/         Device drivers
│   ├── uart.c / .h      PL011 serial port
│   └── watchdog.c       Raspberry Pi reset (M4)
├── kernel/          The kernel's own logic, independent of CPU and board details
│   ├── main.c           kmain(): the first C function, and the order things start in
│   ├── panic.c
│   ├── syscall.c        system-call table (M3)
│   ├── uaccess.c        safe copying to and from user memory (M3)
│   └── user_loader.c    loading and restarting the user program (M3)
├── lib/             Small helpers shared by kernel and user code (compiled for each)
│   ├── printf.c / .h
│   └── string.c / .h
├── user/            The user program: the shell
│   ├── start.S          user-mode entry point (M3)
│   ├── syscalls.S / .h  system-call wrappers (M3)
│   ├── shell.c          line editor, parser, dispatch
│   └── commands.c       built-in commands
├── tests/           run.py and shell_cases.txt
├── tools/           Helper scripts (line counter, firmware fetch)
├── docs/            The guided tour and diagrams
└── prd/             These documents
```

| ID | Pri | Requirement |
|----|-----|-------------|
| LAY-1 | P0 | No directory nesting below the first level (`prd/` included). New code goes into an existing directory, or a new top-level one if it really is a new concern. |
| LAY-2 | P0 | Each top-level code directory starts with a short `README.md` (≤ 30 lines): what lives here, which file to read first, and how it connects to the neighbouring directories. |
| LAY-3 | P0 | File names are full, lowercase words (`exceptions.c`, not `exc.c`). Hyphens in board names, underscores in C file names. |
| LAY-4 | P1 | Each file covers one concept, with a soft limit of about 300 lines. Split by concept rather than by line count. |
| LAY-5 | P0 | The board is selected by `BOARD=<name>`, which picks `board/<name>.c/.h`. The kernel load address is passed to `linker.ld` with `--defsym`, so there is a single linker script. |

## Comment conventions

| ID | Pri | Requirement |
|----|-----|-------------|
| COM-1 | P0 | **File header.** Every source file starts with a block comment covering what the file does, where it fits ("called from `boot.S` after the stack is set up"), what to read next, and references (ARM manual section, PL011 TRM, PRD IDs). |
| COM-2 | P0 | **Function comment.** Every non-trivial function has a comment above it saying what it does, why it exists, and any preconditions ("runs with the MMU off"). Trivial accessors don't need one. |
| COM-3 | P0 | **Assembly is commented line by line,** or in small groups of 2–3 instructions. Assembly is where newcomers get lost, so it gets the most explanation. |
| COM-4 | P0 | **No magic numbers.** Every register bit, address and constant gets a named `#define` or `enum` with a comment naming the register field and its meaning (`#define SCTLR_M (1UL << 0) /* SCTLR_EL1.M: enable the MMU */`). Raw addresses appear only in `board/*.h`. |
| COM-5 | P0 | **Spell out acronyms** the first time they appear in each file: "EL1 (Exception Level 1, where the kernel runs)". |
| COM-6 | P0 | **Explain the why.** Comments say *why* (`/* zero .bss: C expects globals without an initializer to start at 0 */`), not just *what* (`/* clear bss */`). |
| COM-7 | P1 | **Small diagrams** where a picture helps (register layouts, memory maps, stack frames), drawn in ASCII inside the comment. |
| COM-8 | P1 | **Traceability.** Code that implements a PRD requirement cites its ID (`/* BOOT-5 */`) so readers can find the reasoning. |
| COM-9 | P0 | **A gentle tone.** Write for a curious beginner: plain words, no "obviously" or "simply", and no unexplained jargon. When something is genuinely tricky, say so ("this is the subtle part: …"). |
| COM-10 | P0 | **Comments are reviewed like code.** A PR that changes behaviour updates the comments it makes stale. |

### Example: what "good" looks like

```c
/*
 * uart.c — PL011 serial port driver
 *
 * The UART (Universal Asynchronous Receiver/Transmitter) is how Grazie talks to
 * you: every character you see and type travels through it. QEMU and the
 * Raspberry Pi both have an ARM PL011 UART, so one driver serves both boards;
 * only the base address differs (see board/<name>.h).
 *
 * We use "polling": to send a byte we wait until the transmit queue has room.
 * That's slower than using interrupts, but much simpler to understand. (PRD UART-3)
 *
 * Read next: lib/printf.c, which turns formatted text into calls to uart_putc().
 * Reference: ARM PrimeCell UART (PL011) Technical Reference Manual, section 3.3.
 */

/* Flag Register (FR) bits we care about. */
#define UART_FR_TXFF (1u << 5)  /* Transmit FIFO Full: wait before sending more */
#define UART_FR_RXFE (1u << 4)  /* Receive FIFO Empty: nothing to read yet */
```

```asm
    // Every core starts running here at the same time, but this OS only uses
    // one. MPIDR_EL1 (Multiprocessor Affinity Register) tells each core
    // who it is; its lowest byte is the core number.
    mrs     x0, mpidr_el1       // x0 = this core's ID register
    and     x0, x0, #0xff       // keep only the core number (Aff0)
    cbnz    x0, park_core       // not core 0? go to sleep forever (BOOT-2)
```

## Code style

| ID | Pri | Requirement |
|----|-----|-------------|
| STY-1 | P0 | C11 in a consistent style enforced by a committed `.clang-format` (4-space indent, 100 columns). |
| STY-2 | P0 | Descriptive names: `uart_putc`, `copy_from_user`, `kernel_stack_top`. Common abbreviations (`uart`, `mmu`, `irq`) are allowed if COM-5 explains them. |
| STY-3 | P0 | Prefer clear code to clever code: no bit tricks without a comment, no macro magic, and no pointer arithmetic where an index would do. |
| STY-4 | P1 | Keep functions short (aim for ≤ 40 lines). Early returns are better than deep nesting. |
| STY-5 | P0 | System registers are accessed through named helpers in `cpu/cpu.h` (`read_sysreg(mpidr_el1)`), not inline `asm` scattered across files. |

## Learning aids

| ID | Pri | Requirement |
|----|-----|-------------|
| EDU-1 | P0 | The root `README.md` has a **reading order**: a numbered list of files to read, from `cpu/boot.S` to `user/shell.c`. It's updated with every milestone. |
| EDU-2 | P1 | `docs/tour.md` is a **guided tour**: the boot-to-prompt story in prose, linking to the code. The first version is written in M1 and extended each milestone. |
| EDU-3 | P1 | **A git tag for each finished milestone** (`m1-hello`, `m2-shell`, `m3-isolation`, `m4-metal`), so learners can check out each stage and diff between them. |
| EDU-4 | P2 | `docs/` diagrams for the boot flow, memory map (M1 and M3) and system-call path, in plain-text or Mermaid so they render on GitHub. |
| EDU-5 | P1 | Each milestone's PR description gives a short "what you'll learn from this milestone" summary. |

## Budgets and comments

The line budget in 0000 counts **code lines only**: lines that aren't blank and aren't
only a comment. Comments and blank lines are free, so there is never a reason to
trim an explanation to fit the budget. `make loc` (0003) uses `tools/count_lines.py`
and also prints the comment-to-code ratio, for information only.

## Acceptance criteria

1. Every source file has a COM-1 header, checked by a simple CI lint (`tools/check_headers.py`).
2. No hex literal longer than 2 digits appears outside `board/*.h`, `#define`/`.equ` lines and tests, checked by the same lint (COM-4).
3. `find . -mindepth 3 -type f -not -path './.git/*'` prints nothing (LAY-1), and this is checked in CI.
4. Someone who hasn't seen the project can follow the README's reading order and explain the boot sequence. This is a manual check at each milestone.

## Open questions

None at the moment.

## Changelog

- 2026-12-13: Initial draft (from the decision that Grazie is educational: gentle comments and a shallow layout).
