/*
 * parallels.c — board functions for a Parallels Desktop virtual machine
 *
 * Like QEMU's virt machine, Parallels gives us a PL011 UART and PSCI for
 * powering off and rebooting (board/psci.c), so this file only names the
 * board and starts the UART. What's different about Parallels is how
 * Grazie gets started at all: through UEFI firmware and an EFI loader
 * (efi/), not by loading the kernel directly.
 *
 * Read next: efi/loader.c.
 */
#include "board/board.h"
#include "drivers/uart.h"

const char board_name[] = "parallels";

void board_init(void)
{
    uart_init();
}
