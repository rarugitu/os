# 0001 — Boot & serial console

- Status: Implemented (M1)
- Owner: @rarugitu
- Milestone: M1 (Hello)
- Last updated: 2026-12-13

## Summary

Get from reset to C code on QEMU `virt`, and give the kernel a working serial
console with formatted output and a diagnostic dump for every unexpected exception.
Everything else builds on this.

## Goals

- Deterministic boot path: asm entry → minimal CPU setup → `kmain()` in C.
- PL011 UART driver (polled) for reading and writing bytes.
- A tiny `kprintf` for debugging and for the shell.
- Every exception prints a diagnostic dump and halts. No exception goes unnoticed.

## Non-goals

- Interrupts, timers, SMP, device-tree parsing (see 0000).
- MMU, caches and user mode (see 0005, M3).

## Boot flow

```
QEMU loads kernel.elf → jumps to _start (EL1, MMU off)
  _start (boot.S)
    1. Read MPIDR_EL1; if core ID != 0 → park (wfe loop)
    2. If CurrentEL == EL2 → configure HCR_EL2 (EL1 is AArch64), SPSR_EL2, ELR_EL2 → eret to EL1
    3. Set SP to the top of the boot stack (from the linker script)
    4. Zero .bss
    5. Install the exception vector table (VBAR_EL1)
    6. bl kmain
    7. If kmain returns → halt (wfe loop)
  kmain (main.c)
    uart_init() → print banner → hand off to shell (M2) or halt (M1)
```

## Requirements

### Boot

| ID | Pri | Requirement |
|----|-----|-------------|
| BOOT-1 | P0 | Entry symbol `_start` in `boot.S` is the ELF entry point and the first byte of the flat binary. |
| BOOT-2 | P0 | Only core 0 (`MPIDR_EL1.Aff0 == 0`) continues. All other cores park in a `wfe` loop. |
| BOOT-3 | P0 | If entered at EL2, drop to EL1h with DAIF masked. If entered at EL1, continue. EL3 entry is out of scope. |
| BOOT-4 | P0 | Set up a statically allocated 4 KiB boot stack, 16-byte aligned, placed in `.bss`. |
| BOOT-5 | P0 | Zero `.bss` before calling C, using linker-provided `__bss_start` and `__bss_end`. |
| BOOT-6 | P0 | Linker script places the image at `0x4008_0000` on QEMU `virt`, outside the low RAM area where QEMU writes the DTB. |
| BOOT-7 | P0 | The C code must not depend on `.data` initializers needing relocation; the image runs at its link address. |
| BOOT-8 | P1 | Print a banner with the version (git short hash), current EL and the `CNTFRQ_EL0` frequency. |

### UART (PL011)

| ID | Pri | Requirement |
|----|-----|-------------|
| UART-1 | P0 | Driver API: `uart_init()`, `uart_putc(char)`, `uart_getc() -> int` (blocking), `uart_puts(const char*)`. |
| UART-2 | P0 | The base address comes from the board layer (`BOARD_UART_BASE`): `0x0900_0000` on QEMU `virt`. |
| UART-3 | P0 | Polled I/O using the `FR` register (`TXFF`, `RXFE`). No interrupts. |
| UART-4 | P0 | `uart_putc('\n')` sends `"\r\n"` so terminals render correctly. |
| UART-5 | P1 | `uart_init()` sets 115200 8N1 and enables the FIFOs. QEMU ignores this, but real hardware (0004) needs it. |
| UART-6 | P2 | Non-blocking `uart_trygetc() -> int` (returns -1 if no byte is waiting). |

### Formatted output

| ID | Pri | Requirement |
|----|-----|-------------|
| PRN-1 | P0 | `kprintf(fmt, ...)` supports `%s %c %d %u %x %p %%`, plus `%lx`/`%lu`/`%ld` for 64-bit values. |
| PRN-2 | P1 | Zero-padding and width for integers (e.g. `%016lx`) for register dumps. |
| PRN-3 | P0 | No heap, no floats, and no buffers larger than 32 bytes on the stack. |
| PRN-4 | P0 | Minimal `memset`, `memcpy`, `memcmp`, `strlen` and `strcmp` in `lib/` (the compiler may emit calls to the first three). |

### Exceptions

| ID | Pri | Requirement |
|----|-----|-------------|
| EXC-1 | P0 | A 2 KiB-aligned vector table with all 16 entries installed in `VBAR_EL1` before `kmain`. |
| EXC-2 | P0 | Every entry saves x0–x30, then calls one C handler with the vector index and the values of `ESR_EL1`, `ELR_EL1`, `FAR_EL1` and `SPSR_EL1`. |
| EXC-3 | P0 | The handler prints the exception class (decoded name for common ECs, hex otherwise), the registers above and all GPRs, then halts. |
| EXC-4 | P1 | A `panic(fmt, ...)` function prints a message plus the caller's address and halts. |

## Acceptance criteria

1. `make run` boots in QEMU and prints, within 1 s:
   ```
   Heniek <githash> (EL1, timer 62500000 Hz)
   ```
2. A debug build flag (`make run PANIC_TEST=1`) runs `brk #0` after the banner, and the dump prints `EC=0x3c (BRK)` and the faulting `ELR`.
3. A debug build (`make run ABORT_TEST=1`) that reads `0x4800_0000` prints a data-abort dump instead of hanging silently. That address is the first one past the end of the 128 MiB of RAM, where nothing is mapped. (`0x0` won't work: it's flash on `virt` and reads fine.)
4. `make gdb` lets GDB attach, stop at `kmain`, and step through it.
5. The flat binary is ≤ 8 KiB at the end of M1.

## Technical notes

- **MMU off implies Device memory** (in M1–M2; 0005 turns the MMU on in M3, and the
  boot path below still runs with it off). With the MMU disabled, EL1 data accesses are
  treated as Device-nGnRnE. As a result:
  - Unaligned accesses fault, so compile with **`-mstrict-align`**.
  - Exclusive loads/stores (`ldxr`/`stxr`) are unreliable. We are single-core, so we use no atomics.
- **No FP/SIMD.** Compile with **`-mgeneral-regs-only`** so the compiler never
  uses vector registers for `memcpy`, struct copies and the like. We never enable FP in `CPACR_EL1`.
- **Freestanding flags:** `-ffreestanding -nostdlib -fno-builtin -fno-stack-protector
  -fno-pic -mcmodel=small -Os -Wall -Wextra -Werror`.
- **QEMU's start state:** `-M virt` without `virtualization=on` starts the CPU at EL1
  with the MMU off. The EL2 path is still required for the Raspberry Pi (0004) and
  can be tested with `-M virt,virtualization=on`.
- **Source layout** (follows 0006; directories are one level deep):
  ```
  cpu/boot.S          entry, EL drop, stack, bss
  cpu/vectors.S       exception vector table
  cpu/exceptions.c    exception decoding and dump
  cpu/cpu.h           named system-register bits and helpers
  board/qemu-virt.h   BOARD_UART_BASE, RAM layout
  drivers/uart.c      PL011 driver
  kernel/main.c       kmain
  kernel/panic.c
  lib/printf.c lib/string.c
  linker.ld
  ```
- **Comments:** this milestone contains the hardest code for newcomers (assembly, system
  registers, exception levels), so follow 0006 COM-1 to COM-9 strictly. `boot.S` should read
  like a story, and `docs/tour.md` (0006 EDU-2) starts here.

## Decisions

| # | Question | Decision | Date |
|---|----------|----------|------|
| D1 | Print the DTB pointer (`x0` at entry) in the banner? | **No.** Nothing uses it until a device-tree PRD exists. | 2026-12-13 |
| D2 | Which address triggers the data-abort test? | **`0x4800_0000`**, the first address past 128 MiB of RAM (see V2). | 2026-12-13 |

## Verification tasks (during M1)

- [x] V1: Confirm that QEMU's DTB placement for a bare ELF image never overlaps `0x4008_0000` (expected: the DTB goes at `0x4000_0000`, limited to the space below the ELF's lowest address). **Done:** the kernel boots and runs normally at `0x4008_0000`.
- [x] V2: Confirm that QEMU raises a synchronous external abort (not a silent read of 0) for `0x4800_0000`. If it doesn't, pick another hole in the `virt` memory map. **Done:** QEMU 10.0 reports `ESR_EL1=0x96000010` (EC 0x25, synchronous external abort) with `FAR_EL1=0x48000000`.

## Changelog

- 2026-12-13: Initial draft.
- 2026-12-13: Decided D1–D2. The remaining items are verification tasks.
- 2026-12-13: Implemented in M1. V1 and V2 verified. M1 powers off after the banner (instead of halting) so tests can check a clean exit. The source layout follows 0006 (`kernel/console.c` holds `kprintf`).
