/*
 * qemu-virt.c — board functions for QEMU's "virt" machine
 *
 * QEMU's virt machine needs almost nothing from us: its UART works as soon
 * as we configure it, and powering off and rebooting go through PSCI,
 * which QEMU implements itself (board/psci.c). So this file only names the
 * board and starts the UART.
 *
 * Read next: board/psci.c, then drivers/uart.c.
 */
#include "board/board.h"
#include "drivers/uart.h"

const char board_name[] = "qemu-virt";

void board_init(void)
{
    uart_init();
}
