# Product Requirements Documents

This directory holds the PRDs for **Heniek**, a minimal operating
system written from scratch, first in C and since PRD 0012 in Rust, with a
little AArch64 assembly.

## Index

| ID   | Title                                              | Status | Milestone |
|------|----------------------------------------------------|--------|-----------|
| 0000 | [Vision & scope](0000-vision.md)                   | Draft  | —         |
| 0006 | [Code style, comments & layout](0006-code-style-and-layout.md) | Draft | all |
| 0001 | [Boot & serial console](0001-boot-and-console.md)  | Implemented | M1   |
| 0002 | [Interactive shell](0002-shell.md)                 | Implemented | M2   |
| 0003 | [Build, test & CI](0003-build-test-ci.md)          | Implemented | M1–M3 |
| 0005 | [Kernel/user isolation](0005-user-mode-isolation.md) | Implemented | M3  |
| 0004 | [Raspberry Pi port](0004-raspberry-pi.md)          | Implemented (hardware check pending) | M4 |
| 0007 | [Running under Parallels Desktop](0007-parallels.md) | Implemented, verified in Parallels | M5 |
| 0008 | [Booting from a USB stick](0008-usb-stick.md) | Implemented (real Pi check pending) | M6 |
| 0009 | [A console on the screen: HDMI on the Pi, the window in Parallels](0009-hdmi-console.md) | Implemented, verified in Parallels (real Pi check pending) | M6 |
| 0010 | [USB keyboard and mouse](0010-usb-input.md) | Implemented, verified on a Pi 4 and in Parallels | M6 |
| 0011 | [An idle CPU: sleeping between key presses](0011-idle-cpu.md) | Implemented | M7 |
| 0012 | [Heniek in Rust](0012-rust.md) | Implemented, verified in Parallels (real Pi check pending) | after M7 |

The table is ordered by milestone. IDs follow the order in which PRDs were written.

Start with **0000**. It defines the goals, non-goals and constraints that every
other PRD inherits. Then read **0006**: Heniek is an educational project, and 0006 sets
the rules for comments, code style and the (shallow) directory layout that every line of code follows.

## Conventions

- **File names:** `NNNN-short-slug.md`. IDs are never reused.
- **Status:** `Draft` → `In review` → `Accepted` → `Implemented`, or `Superseded by NNNN`.
- **Requirement IDs:** each PRD gives its requirements a prefix (e.g. `BOOT-3`,
  `SH-7`) so code, tests and commits can cite them.
- **Priority:** `P0` = required for the milestone, `P1` = should have,
  `P2` = nice to have / stretch.
- **Changing an accepted PRD:** edit it in a PR and add a line to its *Changelog*.
  If the direction changes substantially, write a new PRD and mark the old one
  superseded.

## Template

```markdown
# NNNN — Title

- Status: Draft
- Owner:
- Milestone:
- Last updated: YYYY-MM-DD

## Summary
## Goals
## Non-goals
## Requirements      (table: ID | Priority | Requirement)
## Acceptance criteria
## Technical notes
## Decisions         (table: # | Question | Decision | Date)
## Open questions    (decisions still needed; move each to Decisions once answered)
## Verification tasks (facts to check while implementing; not decisions)
## Changelog
```
