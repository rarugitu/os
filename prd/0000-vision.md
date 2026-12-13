# 0000 — Vision & scope

- Status: Draft
- Owner: @rarugitu
- Milestone: —
- Last updated: 2026-12-13

## Summary

Heniek is the smallest useful operating system we can write from scratch:
an AArch64 kernel in freestanding C plus a small amount of assembly. It boots,
talks over a serial console, and runs an interactive shell. From M3 on, the shell
runs as an unprivileged **user-space** program (EL0), separated from the kernel
(EL1) by the MMU. It runs first on QEMU's `virt` machine and then on a Raspberry Pi.

"Tiny" means two things, with the budgets growing per milestone (see *Size budgets*):

1. **Small binary:** the whole image (kernel and built-in user program) fits in **≤ 24 KiB** at M3.
2. **Small codebase:** one person should be able to read all of it in one sitting
   (**≤ 2,000 code lines** of C + asm at M3, excluding tests and tooling). Comments
   and blank lines don't count, so explanations are never cut to meet the budget.

## Why

- **Learning:** understand exactly what happens between power-on and a prompt,
  with no firmware abstractions, libc or bootloader frameworks hiding it.
- **Foundation:** a clean, well-documented base that later PRDs can extend
  (interrupts, timers, memory management, tasks) without rewrites.
- **Constraint as a feature:** a hard size budget forces simple designs and
  makes every added byte a deliberate decision.

## Target users

| User | Need |
|------|------|
| **Learners (primary)** | People who know basic C but have never written an OS or ARM assembly. They need code they can read from start to finish, with comments that explain the *why*. |
| The author(s) | A hands-on systems-programming project they fully understand. |

**Heniek is an educational project.** Whenever "smaller" and "easier to
understand" conflict, easier to understand wins. 0006 turns this into concrete rules
for comments, style and directory layout.

## Goals

| ID | Goal |
|----|------|
| G1 | Boot on `qemu-system-aarch64 -M virt` and reach a shell prompt over serial. |
| G2 | Provide an interactive shell with a small set of built-in commands. |
| G3 | Stay within the size budgets (binary and lines of code), and enforce them in CI. |
| G4 | Make the build and an automated boot test reproducible with one command each. |
| G5 | Boot the same kernel source on a Raspberry Pi with only a board-specific layer changed. |
| G6 | Separate kernel space from user space: the shell runs at EL0, can't touch kernel memory, and reaches the kernel only through system calls. The kernel survives any user-program fault. |
| G7 | Be easy to learn from: every file is gently commented, the directory tree is one level deep, and a reading order plus a guided tour lead from power-on to the prompt (0006). |

## Non-goals (for now)

These are deliberately excluded to keep the OS tiny. Each could get its own future PRD.

- More than one user program at a time: no processes, `fork`/`exec`, or per-process address spaces
- Preemptive multitasking or a scheduler
- Virtual memory beyond one static identity map: no demand paging, swapping or `mmap`
- Interrupt-driven I/O (the UART and USB are polled); a GIC beyond what idling and
  stopping a runaway program need (M7, 0011)
- Filesystems, block devices, loading programs from disk
- Networking, USB, graphics/framebuffer, keyboard drivers (input comes over serial)
- Multi-core (SMP): secondary cores are parked
- Device-tree parsing (v1 hardcodes device addresses per board)
- x86, RISC-V or any other architecture
- POSIX compatibility or a libc

## Platform decisions

| Decision | Choice | Rationale |
|----------|--------|-----------|
| Architecture | AArch64 (ARMv8-A) | Modern, clean exception model; matches common ARM dev hosts. |
| Primary target | QEMU `virt`, `cortex-a72`, 1 core, 128 MiB | Free, fast iteration, debuggable with GDB. |
| Secondary target | Raspberry Pi 4B (see 0004) | Real hardware milestone. Same Cortex-A72 core as the QEMU target. |
| Language | C11 (freestanding) + GNU-syntax AArch64 asm | Small output, transparent codegen. |
| Toolchain | `clang` + `ld.lld` (GCC `aarch64-none-elf` also supported) | One cross toolchain on macOS and Linux. |
| Console | PL011 UART, polled | One driver gives both input and output. |
| Exception level | Kernel at EL1; from M3, user programs at EL0 | Drops from EL2 if started there (Raspberry Pi). |
| Memory | MMU off in M1–M2; MMU on with a static identity map from M3 | Debug the boot path first, then add protection. |
| Output format | ELF for QEMU and GDB; flat binary for the Pi and size accounting | |
| License | MIT | Permissive, and familiar to anyone who wants to reuse the code. |

## Milestones

| Milestone | Scope | PRDs | Exit criteria |
|-----------|-------|------|---------------|
| **M1: Hello** | Boot, UART driver, `kprintf`, exception reporting, build and smoke test | 0001, 0003 | `make run` prints a banner; CI boots it headless and checks the banner. |
| **M2: Shell** | Line editor, command dispatch, built-in commands | 0002, 0003 | CI runs a scripted shell session and every command passes. |
| **M3: Isolation** | MMU on, kernel/user split, the shell moves to EL0, system calls | 0005, 0003 | Every `fault` test kills and restarts the shell while the kernel keeps running. |
| **M4: Metal** | Raspberry Pi board layer, SD-card image | 0004 | Shell prompt (in user mode) on a real Pi over a USB-serial adapter. |
| **M5: Parallels** | EFI loader, Parallels board layer, one-command runs on a Mac | 0007 | After a one-time VM setup, `make parallels` reaches the prompt in a Parallels Standard VM; CI boots the EFI loader under QEMU + edk2. |
| **M6: Stick, Screen and USB** | A ready-to-write disk image and a safe writer on macOS; a text console on the Pi's HDMI screen and in the Parallels window; PCIe, xHCI, USB hubs, and a keyboard and mouse on both | 0008, 0009, 0010 | A Pi 4B boots from a USB stick and runs the shell on an HDMI screen with a USB keyboard and mouse, with no serial adapter; a Parallels VM does the same in its window. CI checks the image, reads the screen under QEMU `raspi4b`, and types through `qemu-xhci` under QEMU `virt`. |

| **M7: Interrupts** | The CPU sleeps (`wfi`) while Heniek waits for input, woken by the timer through the GIC, so an idle VM doesn't use a whole host core; Ctrl+C stops a looping user program | 0011 | An idle Parallels VM uses a few percent CPU instead of 100%; CI measures QEMU's CPU time at the prompt and tests GICv2 and GICv3. |

Likely next PRDs (not yet written): a simple page allocator, multiple user programs with
cooperative or preemptive scheduling.

## Size budgets

The budgets are enforced by `make size` and `make loc` (0003). They may grow only by editing this table.

**Image size** means the size of the whole flat binary (`kernel.bin`) as loaded: kernel
code, read-only data, initialized data and the built-in user program. `.bss`,
stacks and page tables aren't stored in the file, so they don't count.

**Code lines** are lines that are neither blank nor only a comment. Comments are
free (0006).

| Milestone | Flat image | C + asm code lines |
|-----------|-----------|---------------|
| M1 | ≤ 8 KiB | ≤ 1,000 |
| M2 | ≤ 16 KiB | ≤ 1,500 |
| M3 | ≤ 24 KiB | ≤ 2,000 |
| M4 | ≤ 24 KiB | ≤ 2,000 |
| M5 | ≤ 24 KiB, plus ≤ 4 KiB for the EFI loader (0007 D4) | ≤ 2,400 |
| M6 | ≤ 64 KiB, plus ≤ 6 KiB for the EFI loader (0008 D6, D8) | ≤ 5,500 |
| M7 | ≤ 64 KiB, plus ≤ 6 KiB for the EFI loader | ≤ 6,500, which also makes room for 0010 part B (0011 D6) |

## Security model

- **M1–M2: none.** All code runs at EL1 with the MMU off, so any code can read or write
  any address. This is acceptable only because the single program, the shell, is part of the kernel.
- **From M3:** two protection domains, kernel (EL1) and user (EL0), enforced by the
  MMU's access permissions and execute-never bits. The kernel trusts nothing it receives from user
  space and checks every pointer it's given. There is still no isolation *between* user
  programs, because there is only one. Not in scope: side-channel attacks (Spectre and similar),
  physical attackers, firmware.

## Success metrics

- Image and line counts within the current milestone's budget at every merge to `main`
- Time from `make run` to the prompt ≤ 1 s on QEMU
- Zero compiler warnings with `-Wall -Wextra -Werror`
- Automated boot and shell tests run on every PR in ≤ 2 min

## Guiding principles

1. **Readable over clever.** We save bytes by leaving features out, not by obfuscating code.
   Every file is written for a curious beginner, with gentle comments that explain the
   why, named constants, and a shallow, predictable layout (0006).
2. **No hidden code.** No libc, no third-party runtime; every instruction that runs is ours (plus firmware on the Pi).
3. **Board details live in one place.** Everything board-specific goes behind a small `board_*` interface.
4. **Fail loudly.** Every unexpected kernel exception prints a diagnostic dump and halts.
   User faults (M3+) are reported in one line, and the user program is restarted.

## Decisions

| # | Question | Decision | Date |
|---|----------|----------|------|
| D1 | Project name | **Heniek** (renamed from "Grazie" on 2026-12-13; that name had replaced the working name "tiny-os", which was easy to confuse with TinyOS) | 2026-12-13 |
| D2 | License | **MIT** (`LICENSE` at the repo root) | 2026-12-13 |
| D3 | Raspberry Pi model for M4 | **Pi 4B** (see 0004) | 2026-12-13 |
| D4 | What the size budget counts | **The whole flat image**, `.bss` excluded (see *Size budgets*) | 2026-12-13 |

## Open questions

None at the moment.

## Changelog

- 2026-12-13: Initial draft.
- 2026-12-13: Added M3 Isolation (0005, kernel/user split). The Raspberry Pi port moves to M4. Added per-milestone size budgets and a security-model section.
- 2026-12-13: Added M5 Parallels (0007) and its budgets.
- 2026-12-13: Added M6 "Stick, Screen and USB" (0008–0010) and its budgets.
- 2026-12-13: Renamed the project from Grazie to Heniek (D1).
- 2026-12-13: M6 also brings the screen and USB input to Parallels; the EFI loader's budget is 6 KiB (0008 D8).
- 2026-12-13: Decided D1–D4 (the name is Heniek, MIT license, Pi 4B, budget counts the whole image).
- 2026-12-13: Heniek is explicitly educational. Added learners as the primary users, goal G7 and PRD 0006. The line budget now counts code lines only.
- 2026-12-13: Added M7 "Interrupts" (0011): an idle CPU, and Ctrl+C for runaway programs; its line budget is 6,500 (0011 D6).
