/*
 * idle.c — letting the CPU sleep while it waits, and stopping a runaway
 *          program with Ctrl+C (PRD 0011, M7)
 *
 * Until M7, Heniek waited for a key by asking "anything typed?" millions of
 * times a second: 100% of a core, all the time. Now it asks once, and if the
 * answer is no, it sleeps with `wfi` ("wait for interrupt") until the timer
 * wakes it 1 ms later, then asks again (IDLE-1):
 *
 *     ask ── nothing ──> set the timer for 1 ms ──> wfi ... zzz ... ──┐
 *      ^                                                              │
 *      └──────────────────── the timer's interrupt ───────────────────┘
 *
 * The kernel keeps interrupts masked (DAIF.I), so the interrupt is never
 * "taken": no handler runs, `wfi` just returns. Why poll every 1 ms rather
 * than have the keyboard and USB interrupt us? See PRD 0011 T8: one timer
 * interrupt is all it takes, and a person can't type faster than 1 ms.
 *
 * Step two: while a user program runs, interrupts are not masked, and the
 * same timer ticks every 1 ms (USER_TICK_US). Each tick jumps to the vector
 * table's "lower EL, IRQ" slot (cpu/vectors.S), which saves the program's
 * registers and calls handle_user_interrupt() below. That looks for Ctrl+C
 * and, if it's there, stops the program, like a fault does. So a program
 * stuck in a loop (try the shell's `spin`) can be stopped without a reboot.
 *
 * The timer is always set when the kernel returns to the program: the
 * interrupt handler sets it again, and so does cpu_idle() when it wakes up.
 * A system call that doesn't sleep leaves it as it was.
 *
 * Read next: drivers/gic.c (how the interrupt gets to us), drivers/timer.h.
 * Reference: Arm ARM, C6.2.355 (WFI), D1.3.6 (interrupt masking).
 */
#include <stdint.h>

#include "kernel/kernel.h"
#include "kernel/user.h"
#include "cpu/cpu.h"
#include "drivers/gic.h"
#include "drivers/timer.h"

#define IDLE_TICK_US   1000  /* how long to sleep before looking again (0011 D2) */
/* How often to look for Ctrl+C (and read the USB devices) while a program
 * runs. As often as when idle: each tick reads one report per mouse, and
 * Parallels' mouse queues every move as its own report, so a slower tick
 * fell behind and the pointer lagged while `spin` ran. ~1,000 short
 * interrupts a second cost a program well under 1% of the CPU. */
#define USER_TICK_US   IDLE_TICK_US
#define PERMILLE       1000

#ifdef IDLE_DEBUG
#define REPORT_EVERY_S 2
extern uint32_t xhci_events; /* drivers/xhci.c */

/* make IDLE_DEBUG=1: every 2 s, how the CPU spent them. Few wake-ups that
 * each sleep ~1 ms are what we want; short sleeps mean something wakes wfi
 * early, long awake times mean the work between sleeps is slow. */
static void report(uint64_t asleep)
{
    static uint64_t start, slept, sleeps;
    static uint32_t events;
    uint64_t now = read_sysreg(cntpct_el0);
    uint64_t per_us = read_sysreg(cntfrq_el0) / MICROSECONDS;
    sleeps++;
    slept += asleep;
    if (start == 0) {
        start = now;
    } else if (now - start >= REPORT_EVERY_S * read_sysreg(cntfrq_el0)) {
        uint64_t awake = now - start - slept;
        kprintf("idle: %lu sleeps in %d s, each %lu us asleep and %lu us awake, %u USB events\n",
                sleeps, REPORT_EVERY_S, slept / sleeps / per_us, awake / sleeps / per_us,
                xhci_events - events);
        start = now;
        slept = sleeps = 0;
        events = xhci_events;
    }
}
#endif

static int can_sleep;        /* the GIC works: wfi will wake up again */
static uint64_t idle_ticks;  /* counter ticks spent asleep, for `info` (IDLE-4) */

void idle_init(void)
{
    can_sleep = gic_init() == 0;
}

int idle_can_sleep(void)
{
    return can_sleep;
}

void idle_user_tick(void)
{
    if (can_sleep) {
        timer_wake_in(USER_TICK_US);
    }
}

void cpu_idle(void)
{
    if (!can_sleep) {
        return; /* no interrupt controller: keep polling, as before M7 (IDLE-5) */
    }
    uint64_t before = read_sysreg(cntpct_el0);
    timer_wake_in(IDLE_TICK_US);
    __asm__ volatile("wfi"); /* sleep until the timer (or another interrupt) */
    gic_clear_pending();     /* "seen it": or wfi won't sleep next time (Parallels) */
    uint64_t asleep = read_sysreg(cntpct_el0) - before;
    idle_ticks += asleep;
#ifdef IDLE_DEBUG
    report(asleep);
#endif
    idle_user_tick(); /* ready for the program, when we return to it */
}

uint32_t idle_permille(void)
{
    uint64_t since_boot = read_sysreg(cntpct_el0) - kernel_boot_ticks;
    return since_boot ? (uint32_t)(idle_ticks * PERMILLE / since_boot) : 0;
}

/* The program was interrupted (BRK-1). The kernel itself never is (BRK-4):
 * every exception masks interrupts, and the kernel never unmasks them. */
void handle_user_interrupt(struct trap_frame *frame)
{
    (void)frame; /* the registers are saved there, and stay as they were */
    uint32_t interrupt = gic_acknowledge();
    if (interrupt >= GIC_SPECIAL) {
        return; /* "spurious": it went away before we asked. Nothing to finish. */
    }
    gic_end(interrupt); /* before anything else: the shell may restart below */
    if (interrupt != TIMER_PPI) {
        return; /* something the firmware left switched on: not ours */
    }
    if (console_take_ctrl_c()) {
        user_program_stopped(); /* never returns */
    }
    idle_user_tick();
}
