# 0011 — An idle CPU: sleeping between key presses

- Status: Implemented, checked in QEMU (`virt` with GICv2 and GICv3, `raspi4b`, UEFI), in
  Parallels (100% → 21–23%, the pointer keeps up even during `spin`) and on a real Raspberry Pi 4 (`info`: 96.3% idle; Ctrl+C
  stops `spin` from serial and from the USB keyboard)
- Owner: @rarugitu
- Milestone: M7 (Interrupts), after M6
- Last updated: 2026-12-13

## Summary

Heniek never rests. While the shell waits for a key, the kernel asks the serial port and
the USB controller "anything yet?" millions of times a second (`console_getc()`,
0010 HID-6). Nothing is lost by that, but the CPU runs flat out: a Parallels VM shows
**100% CPU** for Heniek sitting at its prompt, a Mac's fans notice, and a Pi 4 runs hot
for nothing.

The fix is the instruction `wfi`, "wait for interrupt": the core stops until an
interrupt arrives. A hypervisor sees `wfi` and takes the virtual CPU off the real one,
so an idle VM costs almost nothing. But `wfi` only ends when an interrupt arrives, and
Heniek has never had one. So M7 brings the smallest useful piece of interrupt
handling:

```
timer         "wake me in 1 ms"        the CPU's own generic timer (CNTV)
  └─ GIC      passes the timer's signal to the core   drivers/gic.c (v2 and v3)
       └─ wfi the core sleeps until then, then checks the UART and USB again
```

Step one needs no interrupt *handler* at all. Interrupts stay masked in the CPU, so it
takes no exception, but a pending one still ends `wfi` (Arm ARM: WFI wake-up events). The
kernel wakes, looks at the keyboard and the UART, and sleeps again.

Step two (Q1) goes on to real interrupt handling. The timer interrupts a running user
program, so **Ctrl+C can stop a program stuck in a loop**. 0000 named that "the likely
next PRD".

## Goals

- An idle Heniek uses almost no CPU: a Parallels VM at the prompt shows a few percent at
  most, instead of 100%. The same holds under QEMU, and on a Pi 4 it runs cooler.
- Keys and mouse moves feel as immediate as now: a key waits at most one timer tick.
- Learners meet interrupts one idea at a time: first an interrupt that only wakes the
  CPU, then (Q1) one that runs a handler.
- It works on every board: QEMU `virt` (GICv2, and GICv3 with `gic-version=3`), the Pi 4
  (GIC-400, a GICv2), and Parallels (GICv3, V1).

## Non-goals

- Interrupt-driven devices: the UART and USB stay polled, but only once per tick.
  USB through MSI is a later PRD.
- The short busy-waits while a USB device is set up stay as they are: a hub port's reset
  (10–500 ms), a port's power coming on (100 ms), the Pi's PCIe link at boot (0010). They
  happen only when a device arrives, not while Heniek waits for input.
- A scheduler, or more than one program at a time (0000).
- Power management beyond `wfi`: no CPU frequency changes, no `PSCI CPU_SUSPEND`.
- Other cores (SMP): they stay parked.

## How it fits together

```
console_getc()                    kernel/console.c
  loop:
    UART has a byte?  → return it
    usb_poll(); key queued?  → return it
    cpu_idle()                    kernel/idle.c
      timer_wake_in(1 ms)         drivers/timer.c: CNTV_TVAL_EL0, CNTV_CTL_EL0
      wfi                         sleeps; the GIC raises the timer's interrupt (PPI 27)
      timer_stop()                the interrupt goes away again: nothing to acknowledge
```

- **The GIC** ("generic interrupt controller") decides which interrupt reaches which
  core. Heniek enables exactly one: the timer's, a "private peripheral interrupt" (PPI)
  that each core has for itself. GICv2 (QEMU `virt` default, the Pi 4) is programmed
  through two memory-mapped blocks, the distributor and the CPU interface. GICv3
  (Parallels) has a distributor, a "redistributor" per core, and system registers
  (`ICC_*_EL1`) instead of the CPU interface block.
- **Where the GIC is:** from the board header (QEMU `virt` started with `make run`, Pi 4),
  or from the ACPI **MADT** table, read by the EFI loader and passed in the boot info
  record (Parallels, QEMU with edk2), like the PCIe address in 0010.
- **The `mouse` command** busy-waits in user mode today (it calls `SYSCALL_MOUSE` over and
  over), so it would still use 100% CPU. The system call now waits, sleeping, until
  something changes or a key is pressed, with a time limit.
- **Without a GIC** (a board where none is found), Heniek polls as before and says so
  once: `idle: no interrupt controller found, polling`.

## Requirements

### Interrupt controller and timer

| ID | Priority | Requirement |
|----|----------|-------------|
| GIC-1 | P0 | `drivers/gic.c`, GICv2: enable the distributor and the CPU interface, set the priority mask, and enable the timer's PPI (with a priority). Nothing else is enabled. |
| GIC-2 | P0 | GICv3: wake this core's redistributor (`GICR_WAKER`), enable the timer's PPI in its SGI/PPI frame, enable system register access (`ICC_SRE_EL1`), the priority mask (`ICC_PMR_EL1`) and group 1 (`ICC_IGRPEN1_EL1`). |
| GIC-3 | P0 | The GIC's version and addresses come from the board header (`BOARD_GICD_BASE`, `BOARD_GICC_BASE`, `BOARD_GICR_BASE`; the version from the CPU, see the implementation notes), or from the boot info record when the EFI loader found an ACPI MADT (boot info version 2). Their 2 MiB blocks are mapped as device memory (`mmu_add_region`, 0010). |
| GIC-4 | P0 | A boot line says what was found: `GIC: v3 at 0x08000000, the CPU sleeps when idle`, or `idle: no interrupt controller found, polling`. |
| TMR-1 | P0 | `drivers/timer.c`: `timer_wake_in(microseconds)` and `timer_stop()`, on the EL1 virtual timer (`CNTV_*`, PPI 27; Q3). The tick is computed from `CNTFRQ_EL0`, which differs per machine: 54 MHz on a real Pi 4, 62.5 MHz in QEMU's `raspi4b`, 24 MHz in Parallels. When started at EL2 (the Pi), `CNTVOFF_EL2` is set to 0 before dropping to EL1, so the virtual counter equals the physical one. |

### Idling

| ID | Priority | Requirement |
|----|----------|-------------|
| IDLE-1 | P0 | `cpu_idle()` (`kernel/idle.c`): arm the timer for one tick (Q2), `wfi`, stop the timer. Interrupts stay masked at EL1 (`DAIF.I`), so no exception is taken. |
| IDLE-2 | P0 | `console_getc()` idles between checks instead of spinning. A key is never lost: the UART's FIFO and the USB controller's event ring hold input while the CPU sleeps. |
| IDLE-3 | P0 | `SYSCALL_MOUSE` waits, idling, until the pointer, the buttons or the key state change, or 100 ms pass. The `mouse` command's output doesn't change. |
| IDLE-4 | P1 | `info` shows how much of the time since boot the CPU slept: `Idle         : 99.7% of the time since boot` (Q5). |
| IDLE-5 | P0 | With no GIC, everything works as today (polling), after the message in GIC-4. Before the GIC is used, `probe_read32()` (0010, `cpu/vectors.S`) checks that something answers at its address, so a machine without one (an emulator that leaves it out) polls instead of crashing, as the Pi kernel does in QEMU without PCIe. |

### Stopping a runaway program (Q1, step two)

| ID | Priority | Requirement |
|----|----------|-------------|
| BRK-1 | P1 | While a user program runs, the timer interrupt is unmasked (the program's `SPSR` has `I` clear) and ticks every 1 ms, as when idle (10 ms at first: see "The tick's length" in the implementation notes). The kernel's IRQ vector saves the program's registers, acknowledges the interrupt at the GIC (`IAR`/`EOIR`, or `ICC_IAR1_EL1`/`ICC_EOIR1_EL1`), and re-arms the timer. |
| BRK-2 | P1 | On each tick the kernel checks the UART and the USB keyboard for Ctrl+C (0x03). If it's there, the program ends with `[stopped by Ctrl+C]`, and the shell starts again, as after a fault (0005). Other keys stay queued for the program. |
| BRK-3 | P1 | A new shell command `spin` loops forever, to try it. |
| BRK-4 | P1 | Interrupts stay masked while the kernel runs (system calls, faults): the kernel is never interrupted, so none of its code has to be re-entrant. |

### Testing

| ID | Priority | Requirement |
|----|----------|-------------|
| TST-29 | P0 | Every existing test still passes. Each one waits at a prompt, so a CPU that never wakes up would hang them all. |
| TST-30 | P0 | QEMU `virt` with `gic-version=3` runs `boot.txt`, `shell.txt` and `usb.txt`, so the GICv3 path (Parallels') is tested in CI. The UEFI tests already cover the MADT path. |
| TST-31 | P0 | `tests/run.py` gets a step `% CPU < N`, which measures QEMU's CPU time over two seconds (`/proc/<pid>/stat` on Linux, `ps` on macOS). `tests/idle.txt` checks that Heniek at its prompt uses less than 25% of a core, and the same during `mouse` (Q4). |
| TST-32 | P1 | `tests/stop.txt`: `spin`, then Ctrl+C over the serial port and over the USB keyboard; the shell comes back (BRK-1 to BRK-3). |
| TST-33 | P0 | The Pi's tests run under QEMU `raspi4b` with its GIC-400 (V6). |

## Acceptance criteria

- A Parallels VM at the Heniek prompt shows at most a few percent CPU in Parallels'
  window or Activity Monitor (V2), and typing and the pointer feel the same as before.
- `make test` passes on every board and toolchain, including the GICv3 and idle tests.
- (Q1 b) `spin`, then Ctrl+C, brings the shell back, over serial and on a USB keyboard.

## Technical notes

- **T1, why `wfi` and not `wfe`:** `wfe` with the timer's "event stream"
  (`CNTKCTL_EL1.EVNTEN`) would need no GIC at all, and on a real Pi it does save power. But
  hypervisors usually let `wfe` return at once (it's meant for short spin-waits; QEMU's
  macOS accelerator ignores it), so a VM would still use 100%. `wfi` is what hypervisors
  wait on.
- **T2, waking without a handler:** a pending interrupt ends `wfi` even while `PSTATE.I`
  masks it (Arm ARM, "wake-up events for WFI"; Linux's idle loop relies on the same). The
  timer's interrupt is level-triggered: it goes away when the timer is stopped or
  re-armed, so step one never acknowledges anything at the GIC.
- **T3, tick length and latency:** at 115,200 baud the PL011's 32-byte receive FIFO fills
  in about 2.8 ms, so a 1 ms tick never loses typed or pasted text. USB events wait in the
  event ring (64 entries), and a key reaches the shell at most 1 ms later.
- **T4, addresses:** QEMU `virt`: GICv2 distributor `0x0800_0000`, CPU interface
  `0x0801_0000`; GICv3 distributor `0x0800_0000`, redistributors `0x080A_0000`. Pi 4
  (GIC-400): distributor `0xFF84_1000`, CPU interface `0xFF84_2000` (V3). Parallels: from
  the MADT (V1).
- **T5, the MADT:** a list of records after a 44-byte header. Type `0x0C` (GIC
  distributor) gives the distributor's address and the GIC version; type `0x0E` (GIC
  redistributor) the redistributors' range; type `0x0B` (GICC, one per core) the CPU
  interface's address for GICv2. The loader passes the first of each (about 40 lines).
- **T6, size estimate:** GIC v2 + v3 ~130 lines, timer and idle ~40, the MADT in the
  loader ~40, the mouse system call ~15, `info` ~10: about 235 code lines for step one.
  Step two adds the IRQ vector path, acknowledging, Ctrl+C and `spin`: ~110 more. With
  0010 finished (hubs and the Pi's PCIe included), the kernel is at 5,326 of 5,500 lines,
  so M7's ~345 don't fit the M6 budget (Q6, D6).
- **T7, CNTVOFF:** at EL1 the virtual counter is the physical one minus `CNTVOFF_EL2`,
  which only EL2 can set. QEMU and Parallels start Heniek at EL1 with a sensible value;
  on the Pi, `cpu/boot.S` sets it to 0 while still at EL2 (V5).
- **T8, why a tick, and not the devices' own interrupts** (the owner asked; D2):
  - *The loop stays the same either way.* Waiting for a key is already an event loop:
    "is there a key? if not, `wfi`". `wfi` ends only when an interrupt is pending, so the
    only question is what raises one. Either way no handler is needed for idling: a masked
    interrupt still wakes `wfi` (T2). Nothing is lost between the check and the `wfi`
    either: an interrupt that arrives in between stays pending, and `wfi` returns at once.
  - *The timer is one interrupt, the same everywhere.* Every Arm core has it (PPI 27, D3).
    Device interrupts are wired differently on each machine:
    - The UART is easy. Its interrupt number is fixed on QEMU `virt` (SPI 1) and the Pi
      (SPI 121). In Parallels it would come from the ACPI SPCR table, which the EFI loader
      would have to read.
    - The USB controller is hard. It sits on PCIe, whose interrupts come one of two ways.
      Legacy INTx is described, under ACPI, in AML bytecode (the DSDT's `_PRT`), and
      reading that needs an AML interpreter: out of the question. MSI is a write to a
      special address, which on a GICv3 (Parallels) belongs to the ITS ("interrupt
      translation service"). The ITS needs command queues and device and interrupt tables,
      a few hundred lines; whether Parallels has one at all, V1's MADT will tell. The Pi's
      PCIe controller has its own MSI unit: more code again.
  - *Some events are times, not devices.* While a key is held, the keyboard sends nothing
    new; Heniek decides "500 ms passed, repeat" (0010 HID-2). So even a fully event-driven
    design needs the timer, as a one-shot alarm ("wake me in 500 ms") instead of a steady
    tick. Linux calls that design "tickless".
  - *What the tick costs.* 1,000 wake-ups a second, each a few microseconds of checking:
    well under 1% of a core on real hardware. In a VM each wake-up also passes through
    the hypervisor, still only a little; Linux guests with a 1,000 Hz tick idle near 0%.
    Compared with today's 100%, the tick gets almost all of the benefit.
  - *Why not a slower tick?* The UART's receive FIFO holds 32 bytes, about 2.8 ms of text
    at 115,200 baud (T3): with 10 ms, pasted text could overflow before Heniek looks. A
    UART interrupt would lift that limit, at the cost of per-machine wiring (above).

## Alternatives considered

- **Keep polling, but slower** (sleep-loop on the counter): still 100% CPU, because a
  loop reading the counter is still a running CPU.
- **`wfe` with the event stream** (T1): no GIC needed, about 10 lines, but probably no
  help in Parallels, where the problem was seen. It could be added as a fallback for
  boards without a GIC (IDLE-5).
- **Tickless, from the devices' own interrupts** (UART, USB through MSI) plus a one-shot
  timer for key repeat and timeouts: the lowest CPU use and the "proper" design, but
  per-machine interrupt wiring, and MSI through the GICv3 ITS in Parallels: perhaps 400
  more lines. A good milestone after M7 (T8).
- **In between: a UART interrupt and a slower tick (10 ms) for USB.** Less of a win than
  it looks: the tick stays, and each machine still needs its UART interrupt wired (T8).

## Decisions

| # | Question | Decision | Date |
|---|----------|----------|------|
| D1 | How much of "interrupts" goes into M7 | **Both steps:** idle with `wfi` (P0), then a real timer interrupt handler so Ctrl+C stops a runaway program, with a `spin` command to try it (P1, BRK-1 to BRK-4). | 2026-12-13 |
| D2 | Tick length | **1 ms**: no key waits noticeably, and pasted serial text is never lost (T3). Asked again "can't we wait for the devices' own events instead?": kept, for the reasons in T8; tickless is a later milestone. Kept again after measuring 21–23% in Parallels (10 ms would give about 2–3%; see the measurements in the implementation notes). | 2026-12-13 |
| D3 | Which timer | **The EL1 virtual timer** (`CNTV`, PPI 27), with `CNTVOFF_EL2` set to 0 on the Pi (T7). The recommended default; the owner didn't object. | 2026-12-13 |
| D4 | Testing that it sleeps | **Measure QEMU's CPU time** in the test runner (TST-31): under 25% of a core at the prompt and during `mouse`. | 2026-12-13 |
| D5 | Showing the idle time | **A line in `info`** (IDLE-4). The recommended default; the owner didn't object. | 2026-12-13 |
| D6 | The line budget | **6,500 code lines for M7** (0000). 0010 part B was finished inside M6's 5,500 after all (5,326), so M7 gets its ~345 lines with room to spare. `MILESTONE` in the Makefile becomes M7 when M7's implementation starts. | 2026-12-13 |

## Open questions

None. Q1–Q6 became D1–D6. (Kept below for the record.)

- **Q1: How much of "interrupts" goes into M7?** (a) **Both steps** (recommended): idle
  with `wfi` (P0), then real interrupt handling so Ctrl+C stops a looping program (P1,
  BRK-1 to BRK-4). It's the vision's next step, and the handler is the classic interrupt
  lesson. (b) Only idling: the smallest change that fixes the 100% CPU; Ctrl+C becomes its
  own PRD later.
- **Q2: How long is a tick?** (a) **1 ms** (recommended): no key waits noticeably and no
  pasted text is lost (T3), and 1,000 wake-ups a second still cost a VM only a few
  percent. (b) 10 ms: even less CPU, but pasting into the serial port could overflow the
  UART's FIFO (unless the UART gets its own interrupt, which is more per-board work).
- **Q3: Which timer?** (a) **The virtual timer** (`CNTV`, PPI 27) (recommended): the one
  hypervisors are built around, and the one Linux guests use. It needs `CNTVOFF_EL2` set
  on the Pi (T7). (b) The EL1 physical timer (`CNTP`, PPI 30): no offset to care about,
  but some hypervisors trap and emulate every access to it.
- **Q4: How do we test that it really sleeps?** (a) **Measure QEMU's CPU time** in the
  test runner (TST-31) (recommended): it fails if someone brings busy-waiting back. (b)
  Only check that everything still works: simpler, but a regression to 100% CPU would go
  unnoticed until someone looks at Parallels.
- **Q5: Show the idle time?** (a) **Yes, a line in `info`** (recommended, IDLE-4): about 10
  lines, and it makes the change visible from inside Heniek. (b) No.
- **Q6: The line budget.** 0010 part B and M7 don't fit 5,500 lines together (T6). (a)
  **M7 budget 6,500** (recommended): room for both, with margin. (b) 6,000: tight. (c)
  Keep 5,500 and shrink something else first.

## Implementation notes (M7): what it took to stop using 100% CPU

The goal was one sentence: don't use a whole CPU core while waiting for a key. Getting
there took more pieces than the `wfi` instruction itself. Each piece below says what was
needed, why, and where it is, so a reader can see the whole chain.

**Measured** (QEMU's CPU time over 2 s at the prompt, `tests/idle.txt`):

| Machine | Before M7 | After M7 |
|---------|-----------|----------|
| QEMU `virt`, GICv2 | 100% | 5% |
| QEMU `virt`, GICv3 (`gic-version=3`) | 100% | 6% |
| QEMU `raspi4b` (four cores) | 400% | 5.5% |
| Parallels on an M5 Mac (Parallels' own CPU figure) | 100% | 21–23% |
| A real Raspberry Pi 4 (`info`, since boot) | 0% idle | 96.3% idle |
| `info` inside Heniek, any of these | — | `Idle : 98–99% of the time since boot` |

Why Parallels stays at about 22% while Heniek is 98.6% idle: `IDLE_DEBUG=1` shows ~1,250
wake-ups a second, each with Heniek awake about 11 µs. The rest is Parallels' own cost per
wake-up (Apple's hypervisor, the emulated GIC and timer), about 180 µs of Mac CPU each.
Heniek can't make that cheaper, only less frequent: a 10 ms tick should give about 2–3%,
but then pasted serial text could overflow the UART's 32-byte FIFO on a real Pi, unless
the UART's own interrupt also woke the CPU (about 40 more lines). Asked after this
measurement, D2 (1 ms) was kept.

### The chain, piece by piece

1. **A timer that can wake the CPU** (TMR-1): `drivers/timer.h`, the EL1 virtual timer.
   `timer_wake_in(us)` writes `CNTFRQ_EL0 × us / 1,000,000` ticks to `CNTV_TVAL_EL0` and
   switches it on; `timer_stop()` switches it off. It is a header with three short inline
   functions, not a `timer.c`: there was nothing left to put in a C file.
2. **An interrupt controller that passes the timer on** (GIC-1, GIC-2): `drivers/gic.c`.
   `wfi` only wakes up when an interrupt reaches the core, and the timer's interrupt goes
   through the GIC first. Exactly one interrupt is switched on: PPI 27, the timer's.
   - **GICv2** (QEMU `virt` by default, the Pi's GIC-400): distributor on, the timer's
     interrupt enabled with a priority, CPU interface on with a priority mask. The
     interrupt's *group* is left as it is: on QEMU (no security extensions) group 0 is what
     a GICv2 hands to IRQs, and on the Pi the firmware already put everything in group 1.
     Setting group 1 on QEMU would make `GICC_IAR` answer "spurious" (1022).
   - **GICv3** (Parallels; QEMU `virt` with `gic-version=3`): this is what Parallels has,
     and it works differently. The private interrupts (our timer) live in the core's own
     *redistributor*, not the distributor; the CPU interface is system registers
     (`ICC_*`), not memory. So: switch the distributor to v3 "affinity routing" (`ARE`),
     find this core's redistributor by walking them and comparing `GICR_TYPER`'s affinity
     with `MPIDR_EL1` (each is 128 KiB, or 256 KiB with `VLPIS`), wake it
     (`GICR_WAKER.ProcessorSleep` off, wait for `ChildrenAsleep` to clear), enable the
     timer there in group 1, then `ICC_SRE_EL1`, `ICC_PMR_EL1`, `ICC_IGRPEN1_EL1`.
   - **Which version?** The MADT says (below). Without it, the CPU says:
     `ID_AA64PFR0_EL1.GIC` is 1 only when a GICv3 CPU interface is present, and that
     decides between the board header's GICC (v2) and GICR (v3) addresses.
3. **Finding the GIC in Parallels** (GIC-3): Parallels publishes no memory map, only ACPI.
   The EFI loader (`efi/loader.c`, `find_gic()`) reads the MADT ("APIC" table): the
   distributor entry (type 0x0C: base, version), the redistributor range (0x0E), and the
   first CPU interface entry (0x0B: GICv2's CPU interface, and a per-core GICR address
   used if there's no 0x0E range). They travel to the kernel in the boot info record,
   which grew four fields and is now **version 2** (`efi/boot_info.h`). The loader grew
   by 349 bytes (4,944 of 6,144). The boot line says where the address came from:
   `GIC: v3 at 0x08000000 (from ACPI's MADT), the CPU sleeps when idle`.
4. **Board headers**: QEMU `virt` has GICD 0x0800_0000, GICC 0x0801_0000 and GICR
   0x080A_0000 (both versions; the CPU picks); the Pi has GICD 0xFF84_1000 and GICC
   0xFF84_2000. There is no `BOARD_GIC_VERSION`: the CPU tells us (point 2).
   Parallels has no GIC addresses in its header: they come from the MADT.
5. **Mapping**: the GIC is set up once, before the MMU is on, like PCI. Afterwards only
   GICv2's CPU interface is used (by the interrupt handler, step two), so only that is
   added with `mmu_add_region()`. The Pi's GIC-400 is just past its 24 MiB device area,
   so it needs that region; `MAX_REGIONS` went from 4 to 6.
6. **Proof that it works, before relying on it** (IDLE-5): `probe_read32()` (0010) checks
   that something answers at the distributor (and redistributor) address. Then
   `gic_init()` sets the timer to "now" and watches `ISR_EL1.I`, which shows a waiting
   interrupt even while interrupts are masked. If it never shows, the next `wfi` would
   sleep forever, so Heniek says `idle: the timer's interrupt doesn't arrive, polling`
   and keeps polling. This check wasn't in the requirements; it makes a wrong address or
   a firmware that keeps the interrupt "secure" harmless.
7. **Sleeping** (IDLE-1, IDLE-2): `kernel/idle.c`, `cpu_idle()`: set the timer for 1 ms,
   `wfi`, count the ticks slept. `console_getc()` calls it between key checks. One
   difference from IDLE-1: instead of stopping the timer after `wfi`, it is set again for
   the user tick (step two), so the timer is always running when the kernel returns
   to the program. Interrupts stay masked in the kernel, so no handler runs; `wfi` just
   returns.
8. **The `mouse` command** (IDLE-3): it asks the kernel for the pointer in a loop, so
   idling in `console_getc()` alone didn't help it. `SYSCALL_MOUSE` now returns when the
   state differs from what the previous call returned, or after 100 ms, sleeping
   meanwhile.
9. **The Pi's other three cores** (found while testing, not in the requirements):
   `raspi4b` still used 302% after all of the above. Cores 1–3 never reach Heniek: the
   firmware (and QEMU's stand-in for it) keeps them in a `wfe` loop that reads the "spin
   table" (one 8-byte slot per core at 0xD8, 0xE0, 0xE8, 0xF0). On a real chip `wfe`
   sleeps; QEMU treats it as "yield", so each waiting core used a whole host CPU.
   `board/rpi4.c` now writes the address of `park_core` (`cpu/boot.S`) into slots 1–3 and
   sends an event (`sev`). The cores jump there and sleep with `wfi`, which (with no
   interrupt ever routed to them) is for good. This is how Linux starts those cores too
   (the device tree's `cpu-release-addr`). `park_core` itself now uses `wfi` instead of
   `wfe` for the same reason. GCC refuses C pointers into the first 4 KiB, so the slots
   are written with an `str` instruction.
10. **Acknowledging what woke us** (found in Parallels, not in the requirements): the
    first Parallels run found the GIC (`GIC: v3 at 0x02010000 (from ACPI's MADT)`) but
    still used 100%, with `info` at 33% idle. `make parallels IDLE_DEBUG=1` (new: every 2 s
    it prints the wake-ups, time asleep and awake for each, and USB events) showed
    about 300,000 wake-ups a second, each under 1 µs asleep: `wfi` returned at once. In
    QEMU the timer's interrupt goes away when the timer is set again. Under Apple's
    hypervisor, Parallels injects it into its emulated GIC, where it stays pending until
    the guest acknowledges it. The idle loop never did (interrupts are masked, so no
    handler runs), so after the first tick (the boot self-test) nothing could make `wfi`
    sleep again. Now `gic_clear_pending()` acknowledges and finishes (`IAR`, `EOIR`)
    whatever is waiting, after every `wfi` and after the self-test. Reading `IAR` works
    with interrupts masked. Also, `gic_init()` now switches off every other interrupt
    (`ICENABLER`) before enabling the timer's, as GIC-1 asks, in case the firmware left
    one on (its own timer, say).
11. **The idle figure** (IDLE-4): `struct system_info` gained `sleeps` and
    `idle_permille`; `info` prints `Idle         : 98.3% of the time since boot`, or
    `never: no interrupt controller, so the CPU polls`.

### Step two: Ctrl+C stops a runaway program

- **Interrupts in user mode only** (BRK-1, BRK-4): `enter_user()` now takes the
  program's `SPSR` from C; with a working GIC it is 0x340 (IRQs unmasked), otherwise
  0x3C0 as before. Taking any exception masks interrupts again, and the kernel never
  unmasks them, so the kernel is never interrupted.
- **The IRQ vector**: slot 9 ("lower EL, IRQ") used to panic; it now goes to
  `user_interrupt_entry` (`cpu/usermode.S`), which shares the register saving and
  restoring with system calls (`SAVE_USER_FRAME`, `return_to_user`).
  `handle_user_interrupt()` (`kernel/idle.c`) acknowledges (`GICC_IAR`/`ICC_IAR1_EL1`),
  ends the interrupt (`EOIR`) *before* anything else (the shell may restart), and re-arms
  the tick.
- **Finding Ctrl+C without losing keys** (BRK-2): `kernel/console.c` got a 64-key queue.
  On each tick `console_take_ctrl_c()` moves everything typed (UART and USB keyboard)
  into it and takes out only Ctrl+C; the other keys wait for the program. `tests/stop.txt`
  checks this: `echo kept` typed during `spin` runs in the restarted shell.
  `[stopped by Ctrl+C]` comes from `user_program_stopped()` (`kernel/user_loader.c`).
- **`spin`** (BRK-3) is in `user/commands.c`.
- **The tick's length** (BRK-1): first 10 ms, since Ctrl+C needs no more. But the tick is
  also the only time the kernel reads the USB devices while a program runs, and each read
  takes one report per mouse (the controller holds one at a time). Parallels' mouse
  queues every move as its own report, so at 100 reads a second the queue grew, and the
  pointer lagged far behind the hand while `spin` ran. Now it ticks every 1 ms, like
  `cpu_idle()` (`USER_TICK_US` = `IDLE_TICK_US`): about 1,000 short interrupts a second,
  well under 1% of a running program's time. A real mouse sums its moves while it waits,
  so on a Pi the slower tick only made the pointer jerkier.

### Tests

- `tests/run.py` has the `% CPU < N` step (TST-31): `/proc/PID/stat` on Linux,
  `ps -o time=` elsewhere, over 2 s, while still reading QEMU's output.
- TST-31/32 are split by what each machine has: `tests/idle.txt` (prompt CPU, `info`) and
  `tests/stop.txt` (serial Ctrl+C) need only a serial port, so they run on QEMU `virt`
  (GICv2 and GICv3) and on the Pi kernel under `raspi4b` (TST-33). The CPU check during
  `mouse`, and Ctrl+C from the USB keyboard, are in `tests/usb.txt`, which has the
  devices.
- TST-30: `make test` also runs `boot.txt`, `shell.txt`, `idle.txt`, `stop.txt` and
  `usb.txt` on `-M virt,gic-version=3`. `tests/efi.txt` now requires the GIC to come from
  the MADT, so the loader's parser is tested too.
- Results: `qemu-virt` 29/29 and `rpi4` 12/12 case files, with clang and with GCC. The
  kernel is 40,968 bytes (budget 65,536); 5,754 of 6,500 code lines.

## Verification tasks

- [x] V1: Parallels' MADT: the GIC version and the distributor and redistributor addresses.
  GICv3, distributor at 0x0201_0000, found by `find_gic()` (no probe change needed).
- [x] V2: Parallels' CPU use for an idle Heniek, before and after (Parallels' window and
  Activity Monitor). Also that keys and the pointer are as responsive as before.
  CPU: 100% → 21–23% (Parallels' window). Keys and the pointer feel as before at the
  prompt; during `spin` the pointer lagged badly with the 10 ms tick, so the tick is now
  1 ms (step two), and with it the pointer keeps up during `spin` too.
- [x] V3: The Pi 4's GIC-400 addresses, and that the firmware's start-up code (armstub)
  leaves the GIC usable from EL1 for non-secure interrupts.
  Yes: the real Pi 4 sleeps through the GIC-400 at 0xFF84_1000, from EL1 after the
  firmware's armstub, and `info` shows 96.3% idle. That figure counts from power-on, so
  it includes start-up (USB through the hubs takes a few seconds) and creeps up the
  longer the Pi waits at the prompt.
- [x] V4: That Parallels takes the virtual CPU off the real one on `wfi` (V2 shows it):
  yes, once the timer's interrupt is acknowledged (implementation note 10).
- [x] V5: `CNTVOFF_EL2` on the Pi: set by the firmware, or garbage unless we set it.
  Moot: `cpu/boot.S` sets it to 0 itself, and the timer wakes the Pi as it should.
- [x] V6: That QEMU's `raspi4b` emulates the GIC-400 at the same addresses: yes, and the
  timer's interrupt arrives there (`GIC: v2 at 0xff841000`, `tests/idle.txt`).
- [x] V7: Step two on a real Pi 4: Ctrl+C stops `spin` (BRK-1 to BRK-3), from the serial
  port and from the USB keyboard, with `[stopped by Ctrl+C]` and the shell back. Keys
  typed during `spin` are kept: `echo kept` waits at the new prompt. The boot line
  `GIC: v2 at 0xff841000` and `info`'s idle figure show up as in QEMU.

## References

- Arm Architecture Reference Manual (Armv8-A): WFI and its wake-up events; the generic
  timer (`CNTV_CTL_EL0`, `CNTV_TVAL_EL0`, `CNTVOFF_EL2`).
- Arm GIC Architecture Specification v3/v4 (IHI 0069) and the GIC-400 TRM (GICv2).
- ACPI 6.5, section 5.2.12: the MADT and its GIC structures.
- QEMU `hw/arm/virt.c` (the memory map); Linux `arch/arm64/kernel/idle.c` (idling with
  interrupts masked).

## Changelog

- 2026-12-13: Initial draft, after the first Parallels runs of 0010 showed 100% CPU at the
  prompt.
- 2026-12-13: Q&A: decided D1–D6 (both steps, 1 ms tick, virtual timer, CPU-time test,
  idle time in `info`, 6,500-line budget).
- 2026-12-13: Brought up to date with 0010 finished (hubs, the Pi's PCIe, checked on a real
  Pi): the size estimate (T6, D6), USB's set-up busy-waits as a non-goal, the probe for
  a missing GIC (IDLE-5), and each machine's timer frequency (TMR-1).
- 2026-12-13: T8 explains why a 1 ms tick and not the devices' own interrupts (D2 kept,
  at the owner's request), and the alternatives list tickless and the in-between option.
- 2026-12-13: Implemented (M7). Implementation notes added: the whole chain it took (timer,
  GICv2 and GICv3, the MADT and boot info version 2, the delivery check, the key queue,
  the `mouse` wait, parking the Pi's other cores), measurements, and where the code
  differs from the requirements. V6 checked.
- 2026-12-13: Parallels' first run: the timer's interrupt stayed pending, so `wfi` never
  slept (33% idle). Fixed by acknowledging it after every `wfi` and switching off every
  other interrupt at start-up; `IDLE_DEBUG=1` added to measure it.
- 2026-12-13: Checked in Parallels: 100% → 21–23%, `info` 98.6% idle (V1, V4). The rest
  is Parallels' cost per wake-up; D2's 1 ms tick kept after that measurement.
- 2026-12-13: Checked on a real Raspberry Pi 4: the GIC-400 works from EL1, `info` shows
  96.3% idle (V3, V5).
- 2026-12-13: Checked step two on the real Pi 4: Ctrl+C stops `spin` from serial and from
  the USB keyboard, and keys typed meanwhile are kept (V7).
- 2026-12-13: The user tick is now 1 ms, like the idle one: at 10 ms the pointer lagged in
  Parallels while `spin` ran (V2; implementation notes, step two).
- 2026-12-13: Checked in Parallels with the 1 ms user tick: the pointer keeps up during
  `spin`, and Ctrl+C still stops it (V2). Every verification task is now checked.
