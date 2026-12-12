# 0000 — Vision & scope

- Status: Draft
- Owner: @rarugitu
- Milestone: —
- Last updated: 2026-12-13

## Summary

tiny-os is the smallest useful operating system we can write from scratch:
an AArch64 kernel in freestanding C plus a small amount of assembly. It boots,
talks over a serial console, and runs a built-in interactive shell. It runs
first on QEMU's `virt` machine and then on a Raspberry Pi.

"Tiny" means two things:

1. **Small binary:** the whole kernel image should fit in **≤ 16 KiB** (stretch goal: ≤ 8 KiB).
2. **Small codebase:** one person should be able to read all of it in one sitting
   (target: **≤ 1,500 lines** of C + asm, excluding tests and tooling).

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
| The author(s) | A hands-on systems-programming project they fully understand. |
| Curious readers | A codebase they can read end-to-end to learn how an AArch64 OS boots. |

## Goals

| ID | Goal |
|----|------|
| G1 | Boot on `qemu-system-aarch64 -M virt` and reach a shell prompt over serial. |
| G2 | Provide an interactive shell with a small set of built-in commands. |
| G3 | Stay within the size budgets (binary and lines of code), and enforce them in CI. |
| G4 | Make the build and an automated boot test reproducible with one command each. |
| G5 | Boot the same kernel source on a Raspberry Pi with only a board-specific layer changed. |

## Non-goals (for now)

These are deliberately excluded to keep the OS tiny. Each could get its own future PRD.

- User mode / EL0, system calls, process isolation
- Preemptive multitasking or a scheduler
- MMU / virtual memory (v1 runs with the MMU **off**)
- Interrupt-driven I/O (v1 polls the UART); GIC support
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
| Secondary target | Raspberry Pi (model TBD, see 0004) | Real hardware milestone. |
| Language | C11 (freestanding) + GNU-syntax AArch64 asm | Small output, transparent codegen. |
| Toolchain | `clang` + `ld.lld` (GCC `aarch64-none-elf` also supported) | One cross toolchain on macOS and Linux. |
| Console | PL011 UART, polled | One driver gives both input and output. |
| Exception level | Kernel runs at EL1 | Drops from EL2 if started there (Raspberry Pi). |
| Output format | ELF for QEMU and GDB; flat binary for the Pi and size accounting | |

## Milestones

| Milestone | Scope | PRDs | Exit criteria |
|-----------|-------|------|---------------|
| **M1: Hello** | Boot, UART driver, `kprintf`, exception reporting, build and smoke test | 0001, 0003 | `make run` prints a banner; CI boots it headless and checks the banner. |
| **M2: Shell** | Line editor, command dispatch, built-in commands | 0002, 0003 | CI runs a scripted shell session and every command passes. |
| **M3: Metal** | Raspberry Pi board layer, SD-card image | 0004 | Shell prompt on a real Pi over a USB-serial adapter. |

Likely next PRDs (not yet written): timer and GIC interrupts, a simple page
allocator, MMU with identity mapping, cooperative tasks.

## Success metrics

- Kernel image (flat binary) ≤ 16 KiB at every merge to `main`
- C + asm source ≤ 1,500 lines
- Time from `make run` to the prompt ≤ 1 s on QEMU
- Zero compiler warnings with `-Wall -Wextra -Werror`
- Automated boot and shell tests run on every PR in ≤ 2 min

## Guiding principles

1. **Readable over clever.** We save bytes by leaving features out, not by obfuscating code.
2. **No hidden code.** No libc, no third-party runtime; every instruction that runs is ours (plus firmware on the Pi).
3. **Board details live in one place.** Everything board-specific goes behind a small `board_*` interface.
4. **Fail loudly.** Every unexpected exception prints a diagnostic dump and halts.

## Open questions

- [ ] Project name (working name: *tiny-os*).
- [ ] License (MIT? BSD-2? 0BSD?).
- [ ] Which Raspberry Pi model is the M3 target (see 0004)?
- [ ] Should the size budget count only `.text` + `.rodata`, or the whole flat image? (Proposed: the whole flat image.)

## Changelog

- 2026-12-13: Initial draft.
