/*
 * board.h — the interface between Grazie and the machine it runs on
 *
 * QEMU's "virt" machine and a Raspberry Pi 4 have the same kind of CPU but
 * different "boards": the UART sits at a different address, RAM starts
 * somewhere else, and rebooting works differently. Everything that differs
 * lives in board/ and is reached only through this header, so the rest of
 * the kernel never needs an #ifdef for a specific machine (PRD 0000,
 * principle 3).
 *
 * Each board provides two files:
 *   board/<name>.h  constants: addresses and clock speeds
 *   board/<name>.c  the functions declared below
 * The Makefile picks the board with BOARD=<name> (default qemu-virt) and
 * passes the constants header's name in BOARD_HEADER, which we include here.
 *
 * Read next: board/qemu-virt.h and board/qemu-virt.c.
 */
#ifndef BOARD_BOARD_H
#define BOARD_BOARD_H

#include BOARD_HEADER /* e.g. "board/qemu-virt.h", chosen by the Makefile */

/* Short machine name for the banner, e.g. "qemu-virt". Defined by the board. */
extern const char board_name[];

/* Prepare the board's devices; afterwards the UART can be used. Called first in kmain(). */
void board_init(void);

/* Switch the machine off. On QEMU this ends the QEMU process. */
__attribute__((noreturn)) void board_power_off(void);

/* Restart the machine from scratch. */
__attribute__((noreturn)) void board_reset(void);

#endif /* BOARD_BOARD_H */
