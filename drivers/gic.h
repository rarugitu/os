/*
 * gic.h — the interrupt controller, just enough for the timer (PRD 0011 GIC-1 to GIC-4)
 *
 * drivers/gic.c finds the GIC, checks something answers there, and lets
 * exactly one interrupt through to this core: the timer's (drivers/timer.h).
 */
#ifndef DRIVERS_GIC_H
#define DRIVERS_GIC_H

#include <stdint.h>

#define GIC_SPECIAL 1020 /* interrupt numbers from here up mean "none after all" */

/* Find and start the GIC, and say so in a boot line. Before the MMU is on.
 * Returns 0 if the timer's interrupt now reaches this core, -1 if not. */
int gic_init(void);

/* In an interrupt handler: "which interrupt is it?" (this also marks it as
 * being handled), then "done with it". */
uint32_t gic_acknowledge(void);
void gic_end(uint32_t interrupt);

/* With interrupts masked (the kernel): acknowledge and finish whatever is
 * waiting, so the next wfi sleeps until something new comes (kernel/idle.c). */
void gic_clear_pending(void);

#endif /* DRIVERS_GIC_H */
