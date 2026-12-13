/*
 * timer.h — the CPU's own timer, used as an alarm clock (PRD 0011 TMR-1)
 *
 * Every Arm core has a "generic timer": a counter that ticks at a fixed rate
 * (CNTFRQ_EL0 ticks per second: 54 MHz on a Pi 4, 62.5 MHz in QEMU's Pi, 24
 * MHz in Parallels), and comparators on it. We use the EL1 virtual timer:
 * write how many ticks to wait into CNTV_TVAL_EL0, switch it on in
 * CNTV_CTL_EL0, and when the wait is over it raises its interrupt, number
 * 27 (TIMER_PPI), at the interrupt controller (drivers/gic.c).
 *
 * The interrupt is "level-triggered": it stays raised until the timer is
 * set again or switched off. So nothing needs to be acknowledged when the
 * kernel only used it to wake up (kernel/idle.c).
 *
 * Read next: drivers/gic.c, then kernel/idle.c.
 * Reference: Arm ARM, D11.2 (the generic timer).
 */
#ifndef DRIVERS_TIMER_H
#define DRIVERS_TIMER_H

#include <stdint.h>

#include "cpu/cpu.h"

#define TIMER_PPI         27  /* the EL1 virtual timer's interrupt, the same on every core */
#define TIMER_ENABLE      1u  /* CNTV_CTL_EL0 bit 0: counting, interrupt when it's over */
#define MICROSECONDS      1000000

/* Raise the timer's interrupt `microseconds` from now. */
static inline void timer_wake_in(uint64_t microseconds)
{
    write_sysreg(cntv_tval_el0, read_sysreg(cntfrq_el0) * microseconds / MICROSECONDS);
    write_sysreg(cntv_ctl_el0, TIMER_ENABLE);
    __asm__ volatile("isb");
}

/* Switch it off: its interrupt goes away with it. */
static inline void timer_stop(void)
{
    write_sysreg(cntv_ctl_el0, 0);
    __asm__ volatile("isb");
}

static inline int timer_running(void)
{
    return (read_sysreg(cntv_ctl_el0) & TIMER_ENABLE) != 0;
}

#endif /* DRIVERS_TIMER_H */
