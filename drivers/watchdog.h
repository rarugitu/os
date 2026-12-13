/*
 * watchdog.h — the Broadcom watchdog, used to reset or halt a Raspberry Pi; see watchdog.c
 */
#ifndef DRIVERS_WATCHDOG_H
#define DRIVERS_WATCHDOG_H

/* Restart the whole board, like pressing a reset button. */
__attribute__((noreturn)) void watchdog_reset(void);

/* Reset into the firmware's "halt" mode: the board stops and waits (power-off). */
__attribute__((noreturn)) void watchdog_halt(void);

#endif /* DRIVERS_WATCHDOG_H */
