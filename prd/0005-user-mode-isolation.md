# 0005 — Kernel/user isolation (MMU + EL0)

- Status: Implemented (M3)
- Owner: @rarugitu
- Milestone: M3 (Isolation)
- Last updated: 2026-12-13

## Summary

Split Heniek into **kernel space** and **user space**. The kernel turns on the
MMU, keeps its own memory unreachable from user mode, and runs the shell as an
unprivileged **EL0** program. The shell reaches the kernel only through system calls
(`svc`). If the shell misbehaves (touches kernel memory, runs a privileged
instruction, jumps into kernel code), the hardware traps it, the kernel kills
it and restarts it, and the kernel itself keeps running.

On AArch64 this is the equivalent of x86 "protected mode" with ring 0 and ring 3:

| Concept | x86 | AArch64 (this PRD) |
|---------|-----|--------------------|
| Kernel privilege | Ring 0 | EL1 |
| User privilege | Ring 3 | EL0 |
| Memory protection | Paging, U/S bit | MMU, stage-1 page tables, `AP` / `UXN` / `PXN` bits |
| Entering the kernel | `syscall` / `int 0x80` | `svc #0` |
| Returning to user mode | `sysret` / `iret` | `eret` |

## Goals

- The kernel survives any bug or malicious action by the user program.
- User code can't read, write or execute kernel memory or devices.
- Kernel code can't be executed from user mode, and user memory can't be executed by the kernel (`PXN`).
- A small, documented system-call interface is the only door into the kernel.
- Stays tiny: one user program, one address space, a static memory map.

## Non-goals

- Multiple processes, `fork`/`exec`, scheduling, context switching between programs
- Per-process address spaces, `TTBR0` switching, ASIDs
- Demand paging, swapping, `mmap`, copy-on-write
- Loading programs from storage (the user program is built into the kernel image)
- PAN/UAO (ARMv8.1+; the Cortex-A72/A53 targets are ARMv8.0), KPTI and side-channel hardening
- Interrupts and preemption (a user program that loops forever hangs the system; this is accepted until a timer PRD exists)

## Design overview

```
                       physical = virtual (identity map, 4 KiB granule, 39-bit VA)
 ┌───────────────────────────┐
 │ device block(s)           │  Device-nGnRE, EL1 only, XN everywhere
 │  e.g. 0x0900_0000 (UART)  │
 ├───────────────────────────┤
 │ kernel 2 MiB block        │  EL1 only. Mapped with 4 KiB L3 pages:
 │  .text  RX (EL1)          │    text RX, rodata R, data/bss/stacks RW+XN
 │  .rodata R                │  never accessible at EL0
 │  .data/.bss RW XN         │
 │  page tables, kstack      │
 ├───────────────────────────┤
 │ user 2 MiB block          │  EL0+EL1 accessible, PXN (kernel can't execute it)
 │  .user.text  RX (EL0)     │
 │  .user.data/bss RW        │
 │  user stack (top)         │
 └───────────────────────────┘
```

- **One set of page tables, built once at boot**, stored in kernel `.bss`. `TTBR0_EL1`
  holds the identity map. `TTBR1` walks are disabled (`TCR_EL1.EPD1=1`).
- **The user program is part of the kernel image.** The linker puts `.user.*` sections
  after the kernel in the file (LMA) but links them at the user block's address (VMA). At boot
  the kernel copies them into the user block and zeroes the user `.bss`. This keeps the flat
  binary small: there's no 2 MiB gap in the file.
- **Entering user mode:** set `SP_EL0` to the user stack top, `ELR_EL1` to the user entry
  point and `SPSR_EL1` to EL0t with DAIF masked, then `eret`.
- **Trap path:** the "lower EL, AArch64, synchronous" vector saves the user registers on the
  kernel stack (`SP_EL1`) and dispatches on `ESR_EL1.EC`. `EC=0x15` (SVC) is a system call;
  anything else is a user fault.

## Requirements

### MMU

| ID | Pri | Requirement |
|----|-----|-------------|
| MMU-1 | P0 | Page tables are built in C at boot from a board-provided memory-map table (`board_mem_regions[]`: base, size, type). No addresses are hardcoded in `kernel/`. |
| MMU-2 | P0 | 4 KiB granule, `T0SZ=25` (39-bit VA, the walk starts at level 1), identity-mapped. Unmapped addresses fault. |
| MMU-3 | P0 | `MAIR_EL1` has attr0 = Device-nGnRE (`0x04`) and attr1 = Normal write-back cacheable (`0xFF`). RAM is Normal and inner-shareable; devices are Device. |
| MMU-4 | P0 | Kernel memory and devices: `AP` = EL1-only, `UXN=1`. User block: `AP` = EL0 read/write, `PXN=1`. |
| MMU-5 | P0 | Turning the MMU on follows the architectural sequence: write MAIR/TCR/TTBR0 → `isb` → `tlbi vmalle1` → `dsb ish` → set `SCTLR_EL1.{M,C,I}` → `isb`. |
| MMU-6 | P0 | Kernel W^X (D1): an L3 table for the kernel block maps `.text` + `.rodata` read-only + executable, and `.data`/`.bss`/stack read/write + XN. The linker script starts the writable part on a new 4 KiB page. (Constants share the code's pages: a separate page would cost up to 4 KiB of image padding, and W^X still holds.) |
| MMU-7 | P0 | A 4 KiB **guard page** below the kernel stack (unmapped), so a stack overflow faults instead of silently corrupting `.bss`. This needs the L3 table from MMU-6. |
| MMU-8 | P0 | After copying the user program, clean the data cache to the point of unification (`dc cvau`) and invalidate the instruction cache (`ic iallu`) before running it. |

### User mode

| ID | Pri | Requirement |
|----|-----|-------------|
| USR-1 | P0 | The shell from 0002 is built as a user program in `user/`, linked into `.user.*` sections. It doesn't link against any kernel symbols (enforced by the build). |
| USR-2 | P0 | User programs get a minimal runtime: `user/start.S` (`_user_start`: call `main`, then `exit`; the stack and bss are already prepared by the kernel), `user/syscalls.S` (system-call wrappers), and the `printf`/`string` helpers from `lib/`, compiled a second time for user mode. |
| USR-3 | P0 | The kernel enters the shell at EL0 with a 16 KiB user stack at the top of the user block. |
| USR-4 | P0 | If the user program exits or faults, the kernel prints one line (`[user exited: N]` or `[user fault: EC=… FAR=… ELR=…]`), resets the user block (copies it again and zeroes `.bss`) and restarts the shell. |
| USR-5 | P0 | A fault or exception while running at EL1 is still a kernel panic (EXC-3 from 0001). |
| USR-6 | P1 | `SCTLR_EL1.UMA=0` and `UCI=0` (no EL0 access to DAIF or cache maintenance). `CNTKCTL_EL1` blocks EL0 from reading the counter registers directly. Time comes from a system call, so the kernel controls everything user code can see. |

### System calls

ABI: the system-call number goes in `x8`, arguments in `x0`–`x5`, the return value in `x0`. Errors are
negative (`-1` EFAULT, `-2` EINVAL, `-3` ENOSYS). The kernel preserves every register except `x0`.

| ID | Pri | No. | Call | Semantics |
|----|-----|-----|------|-----------|
| SYS-1 | P0 | 0 | `exit(int code)` | Ends the user program (see USR-4). |
| SYS-2 | P0 | 1 | `write(const void *buf, size_t len) -> ssize_t` | Writes bytes to the console. |
| SYS-3 | P0 | 2 | `read(void *buf, size_t len) -> ssize_t` | Blocks until at least 1 byte arrives, then returns the bytes available, up to `len`. |
| SYS-4 | P0 | 3 | `uptime() -> uint64_t` | Nanoseconds since boot. |
| SYS-5 | P1 | 4 | `sysinfo(struct sysinfo *out)` | MIDR, timer frequency, kernel base and size, user base and size, EL. Used by `info`. |
| SYS-6 | P1 | 5 | `power(int op)` | `0` = power off, `1` = reboot. |
| SYS-7 | P0 | — | Unknown number | Returns `-ENOSYS`; the user program keeps running. |

### Kernel-side checking of user pointers

| ID | Pri | Requirement |
|----|-----|-------------|
| CHK-1 | P0 | Every pointer argument goes through `user_range_ok(ptr, len)`: the whole range must lie inside the user block, with no overflow when adding `ptr + len`. Otherwise the call returns `-EFAULT`. |
| CHK-2 | P0 | The kernel accesses user memory only through `copy_from_user`/`copy_to_user`, which check ranges and copy in chunks of at most 256 bytes. |
| CHK-3 | P0 | The kernel never dereferences a user pointer before checking it. Without PAN, the hardware won't catch this, so it's a code-review rule and is covered by tests. |

### Shell changes (relative to 0002)

| ID | Pri | Change |
|----|-----|--------|
| SHU-1 | P0 | The shell talks to the console only via `read`/`write`, and `uptime`, `info`, `reboot` and `poweroff` use their system calls. |
| SHU-2 | P0 | `peek ADDR` reads memory **as the user program**: a user address works, while a kernel or device address triggers a user fault and the shell restarts. This doubles as a manual isolation demo. |
| SHU-3 | — | There is no `poke`: it was dropped in 0002 (D1), and writing to arbitrary memory is exactly what isolation forbids. There is also no debug system call for reading kernel memory (D2). Use `make gdb` for that. |
| SHU-4 | P1 | New `fault KIND` command for testing: `kread` (read kernel memory), `kwrite` (write kernel memory), `kexec` (jump into kernel text), `priv` (run `mrs x0, sctlr_el1`, a privileged instruction), `dev` (read the UART registers directly). Every kind must produce a user fault and a shell restart. |

## Acceptance criteria

1. Boot shows the banner, then `MMU on`, then the shell prompt, with the shell running at EL0. `info` reports `EL0` for the shell (the kernel reads the caller's level from `SPSR_EL1`, since EL0 can't read `CurrentEL`) and `EL1` for the kernel.
2. Every `fault KIND` from SHU-4 prints a `[user fault: …]` line, then the prompt returns. The kernel never panics.
3. A test-only system call made with a kernel address (`write(0x40080000, 16)`) returns `-EFAULT` and outputs nothing.
4. The whole 0002 test session still passes, now running in user mode. (Test cases for `peek` at kernel addresses now expect a user fault.)
5. A debug build that recurses infinitely in the kernel hits the guard page (MMU-7) and prints a panic dump instead of corrupting memory.
6. The flat binary is ≤ 24 KiB and the source is ≤ 2,000 lines (0000).

## Technical notes

- **Alignment:** once the MMU is on, RAM is Normal memory and unaligned accesses are allowed.
  The kernel keeps `-mstrict-align` anyway, because code runs before the MMU is turned on.
- **Exclusive load/store instructions** work on Normal cacheable memory after this milestone, but we still don't need them (single core, no interrupts).
- **Without PAN, the kernel can always touch user memory.** CHK-1 to CHK-3 are the only
  protection. Keep every user-memory access in one file (`kernel/uaccess.c`) so it's easy to audit.
- **Cost:** 12 KiB of page tables (L1 + L2 + one L3 for the kernel block), in `.bss`, so not in the image.
  The code cost is about 4–6 KiB, mostly the duplicated `printf` and the trap/system-call glue.
- **Source layout** (follows 0006; directories are one level deep):
  ```
  cpu/mmu.c             table builder, enable sequence
  cpu/usermode.S        enter_user (eret), trap save/restore
  kernel/syscall.c      dispatch table
  kernel/uaccess.c      user_range_ok, copy_{from,to}_user
  kernel/user_loader.c  copy .user.* sections, cache maintenance, restart
  user/start.S user/syscalls.S user/shell.c user/commands.c
  linker.ld             .user.* sections with VMA ≠ LMA
  ```
- **Teaching focus:** this milestone has the most "aha" concepts (page tables, privilege
  levels, the system-call round trip). `cpu/mmu.c` should contain an ASCII diagram of a
  page-table walk for one real address. `docs/tour.md` gets a "life of a system call"
  chapter that follows `write()` from `user/shell.c` through `svc`, the vector table and
  `kernel/syscall.c`, then back via `eret` (0006 COM-7, EDU-2).

## Decisions

| # | Question | Decision | Date |
|---|----------|----------|------|
| D1 | How fine-grained is the mapping? | **2 MiB blocks, plus one 4 KiB-page (L3) table for the kernel block.** Kernel W^X (MMU-6) and the stack guard page (MMU-7) are P0. About 12 KiB of tables. | 2026-12-13 |
| D2 | A debug system call to read kernel memory? | **No.** Isolation stays clean; use GDB to inspect the kernel. | 2026-12-13 |
| D3 | Higher-half kernel (`TTBR1`)? | **No. Identity map for M3.** Revisit when there are multiple processes. | 2026-12-13 |
| D4 | Is a looping user program hanging the machine acceptable? | **Yes, as a documented known limitation** until a timer/interrupt PRD exists. | 2026-12-13 |

## Known limitations

- A user program stuck in an endless loop hangs the system (D4). There's no timer interrupt to take control back.
- The kernel can access user memory without restriction (no PAN on ARMv8.0). CHK-1 to CHK-3 are the only guard against kernel bugs here.

## Implementation notes (M3)

- `struct system_info` gained a `uart_base` field. The `fault dev` command needs a
  device address to poke, and the shell can't include board headers.
- `[user fault: …]` prints `FAR=-` for exceptions that aren't memory aborts (such as
  `fault priv`), because FAR_EL1 then holds a stale value from an earlier fault.
- The guard page is tested too: `make KERNEL_TEST=stack` recurses until the kernel
  stack hits it, and the panic report names the guard page (`tests/crash_stack.txt`).
- The page tables are a fixed pool of six 4 KiB tables in `.bss` (24 KiB: one L1, up
  to four L2, one L3). On QEMU three are used.

## Open questions

None at the moment.

## Changelog

- 2026-12-13: Initial draft.
- 2026-12-13: Decided D1–D4. MMU-6 and MMU-7 are promoted to P0, and a known-limitations section was added.
- 2026-12-13: Paths now follow 0006, and teaching-focus notes were added.
- 2026-12-13: Implemented in M3; see the implementation notes.
