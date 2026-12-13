# 0003 — Build, test & CI

- Status: Implemented (M1–M3)
- Owner: @rarugitu
- Milestone: M1–M3
- Last updated: 2026-12-13

## Summary

One-command builds and runs on macOS and Linux, an automated headless test that
boots the kernel in QEMU and drives the shell, and CI that enforces both the tests
and the size budget on every PR.

## Goals

- Reproducible builds on macOS (Apple Silicon) and Linux (x86-64 and arm64).
- `make test` gives a pass/fail verdict without a human at the terminal.
- CI fails if the size budget or the line budget is exceeded.

## Non-goals

- Hardware-in-the-loop testing on a real Pi (manual, see 0004)
- Unit-test frameworks for host-compiled C (could come later)
- Package managers, Docker images or Nix (allowed later, not required)

## Requirements

### Toolchain

| ID | Pri | Requirement |
|----|-----|-------------|
| BLD-1 | P0 | Default toolchain: `clang` with `--target=aarch64-none-elf` and `ld.lld`. `make TOOLCHAIN=gnu` switches to GCC/binutils, with the tool prefix in `CROSS` (default `aarch64-none-elf-`; `CROSS=aarch64-linux-gnu-` on Ubuntu, `CROSS=` on an ARM64 Linux host). |
| BLD-2 | P0 | Required tools are documented in `README.md`, with install commands for Homebrew (`llvm lld qemu`) and Debian/Ubuntu (`clang lld qemu-system-arm`). |
| BLD-3 | P0 | Builds with `-Werror` and produce no warnings on both toolchains. |
| BLD-4 | P1 | Builds are reproducible: no timestamps in the image. The version string comes from `git describe --always --dirty`. |
| BLD-5 | P0 | (M3) The user program is linked separately first (a partial link of `user/` + `lib/`). The build fails if that link has undefined references, so user code can't call kernel functions (0005 USR-1). |
| BLD-6 | P0 | The current milestone's budget lives in one place (`MILESTONE ?= M2` in the `Makefile`) and is used by `make size` and `make loc`. |

### Make targets

| Target | Pri | Behaviour |
|--------|-----|-----------|
| `make` / `make all` | P0 | Builds `build/<board>/kernel.elf` and `build/<board>/kernel.bin`. |
| `make run` | P0 | Boots in QEMU with `-nographic`, so the serial port is attached to the terminal (`Ctrl-A x` quits). |
| `make gdb` | P1 | Starts QEMU with `-s -S` and prints the matching `gdb`/`lldb` command. |
| `make test` | P0 | Runs the automated boot and shell tests (below). |
| `make size` | P0 | Prints section sizes (kernel and user separately from M3) and the flat-binary size versus the milestone budget in 0000. Fails if over budget. |
| `make loc` | P0 | Counts **code lines** (not blank, not only a comment) of C + asm, excluding `tests/` and `tools/`, using `tools/count_lines.py`. Fails above the milestone budget in 0000, and prints the comment-to-code ratio for information (0006). |
| `make lint` | P0 | Runs `tools/check_headers.py` (every file has a header comment; no magic numbers outside allowed places) and the directory-depth check (0006 LAY-1, COM-1, COM-4). |
| `make clean` | P0 | Removes `build/`. |
| `BOARD=…` | P0 | Selects the board layer. Default `qemu-virt`; `rpi4` arrives in M4. |

### QEMU invocation (reference)

```
qemu-system-aarch64 -M virt -cpu cortex-a72 -smp 1 -m 128M \
  -nic none -nographic -no-reboot -kernel build/qemu-virt/kernel.elf
```

### Automated tests

| ID | Pri | Requirement |
|----|-----|-------------|
| TST-1 | P0 | The test runner is a single script (`tests/run.py`, Python 3, standard library only). It starts QEMU, writes to its stdin and reads its stdout, with a per-step timeout of 5 s and an overall timeout of 30 s. |
| TST-2 | P0 | **Boot test:** the banner and the first prompt appear. |
| TST-3 | P0 | **Shell tests:** each case is `(input, expected-output regex)`, stored as data in `tests/shell_cases.txt`. Covers every P0/P1 command and the line-editor behaviour from 0002. |
| TST-4 | P0 | **Exception test:** a `PANIC_TEST=1` build prints the expected exception dump. |
| TST-5 | P0 | Tests end with `poweroff` and check that QEMU exited with status 0. A hang counts as a failure, not a timeout skip. |
| TST-6 | P1 | When a test fails, the runner prints the full serial transcript. |
| TST-7 | P2 | Also run the tests with `-M virt,virtualization=on` to cover the EL2→EL1 path and the `smc` PSCI conduit. |
| TST-8 | P0 | (M3) **Isolation tests:** run every `fault KIND` (0005 SHU-4). Each must print `[user fault: …]` followed by a fresh prompt, and the session must continue (e.g. `echo ok` still works). Any kernel panic fails the test. |
| TST-9 | P0 | (M3) **System-call tests:** a `TEST_SYSCALLS=1` build adds a hidden `sctest` shell command. It calls every system call with good, bad (kernel address, `ptr + len` overflow) and unknown arguments, and prints the results for the runner to check against expected values (`-EFAULT`, `-ENOSYS`). |

### CI (GitHub Actions)

| ID | Pri | Requirement |
|----|-----|-------------|
| CI-1 | P0 | Runs on every push and pull request on `ubuntu-latest`: build → `make lint` → `make size` → `make loc` → `make test`. |
| CI-2 | P1 | A matrix builds with both clang and GCC. |
| CI-3 | P1 | Uploads `kernel.elf` and `kernel.bin` as artifacts and posts the size (and change since `main`) in the job summary. |
| CI-4 | P0 | Total CI time is ≤ 2 min. |
| CI-5 | P0 | Uses the distro's QEMU (`apt install qemu-system-arm`) and prints `qemu-system-aarch64 --version` in the log, so a behaviour change can be traced to a QEMU upgrade (D2). |

## Acceptance criteria

1. On a fresh macOS or Ubuntu machine with the documented packages installed, `make run` reaches the prompt.
2. `make test` passes locally and in CI. Breaking any shell command turns the run red.
3. Raising the image above the current milestone's budget (e.g. by adding a large `const` array) fails `make size` and CI.
4. (M3) Breaking isolation fails CI. For example, mapping the kernel block as EL0-accessible makes `fault kread` succeed, which turns `make test` red.

## Technical notes

- QEMU `-nographic` connects the guest UART to stdio. Disable the monitor (`-monitor none`) or keep it multiplexed. The test runner must not send `Ctrl-A`.
- QEMU may buffer output, so the runner reads without blocking and matches against the accumulated buffer, not line by line.
- `-no-reboot` turns a guest reset into a QEMU exit, so `reboot` can be tested too.
- `-nic none` removes QEMU's default network card, which needs a firmware file (`efi-virtio.rom`) that minimal installs don't have. Heniek has no network driver anyway.
- Tests use `-display none -serial stdio -monitor none` instead of `-nographic`, so the runner talks straight to the serial port with no `Ctrl-A` escape handling.
- Case-file format (see `tests/README.md`): `< REGEX` waits for output, `> TEXT` types a line, `~ TEXT` sends raw bytes with escapes, `= N` expects QEMU to exit with status N.

## Decisions

| # | Question | Decision | Date |
|---|----------|----------|------|
| D1 | What drives QEMU in the tests? | **Plain Python 3 standard library** (`subprocess` + `selectors`). No pexpect, no Tcl `expect`. | 2026-12-13 |
| D2 | Pin the QEMU version in CI? | **No. Use the distro QEMU and log its version** (CI-5). Pin only if a version difference breaks tests. | 2026-12-13 |

## Open questions

None at the moment.

## Changelog

- 2026-12-13: Initial draft.
- 2026-12-13: Added M3 isolation and system-call tests, per-milestone budgets and a user/kernel link-separation check.
- 2026-12-13: Decided D1–D2 (stdlib runner, distro QEMU). Added CI-5.
- 2026-12-13: `make loc` now counts code lines only. Added `make lint` for the 0006 conventions.
- 2026-12-13: Implemented with M1. The GCC switch is `TOOLCHAIN=gnu` plus `CROSS`. Added `-nic none` and the test-mode QEMU flags. Each toolchain and test variant builds into its own `build/` directory.
