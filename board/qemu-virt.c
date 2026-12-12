/*
 * qemu-virt.c — board functions for QEMU's "virt" machine
 *
 * Two jobs: start the UART, and power off / reset the machine.
 *
 * Powering off uses PSCI, the "Power State Coordination Interface": a
 * standard way for an ARM operating system to ask the firmware to switch
 * the machine off, reboot it, or start more cores. We put a function
 * number in x0 and execute a special "call the firmware" instruction. On
 * QEMU, QEMU itself plays the firmware's part. Which instruction to use (the
 * "conduit") depends on how the machine is configured:
 *
 *   started at EL1 (plain -M virt)          -> hvc (Hypervisor Call)
 *   started at EL2 (-M virt,virtualization=on) -> smc (Secure Monitor Call)
 *
 * so we decide based on the level we booted at (PRD 0002, technical notes).
 *
 * Read next: drivers/uart.c.
 * Reference: Arm DEN0022 "Power State Coordination Interface", section 5.
 */
#include "board/board.h"
#include "drivers/uart.h"
#include "kernel/kernel.h"
#include "cpu/cpu.h"

/* PSCI function numbers (from the PSCI specification, table 5). */
#define PSCI_SYSTEM_OFF   0x84000008U
#define PSCI_SYSTEM_RESET 0x84000009U

const char board_name[] = "qemu-virt";

void board_init(void)
{
    uart_init();
}

/*
 * Ask the firmware (here: QEMU) to perform a PSCI function. The function
 * number goes in x0; "register ... asm("x0")" tells the compiler to keep the
 * variable in exactly that register. If the call works it never returns.
 */
static void psci_call(uint64_t function)
{
    register uint64_t x0 __asm__("x0") = function;

    if (kernel_boot_el == 2) {
        __asm__ volatile("smc #0" : "+r"(x0) : : "memory");
    } else {
        __asm__ volatile("hvc #0" : "+r"(x0) : : "memory");
    }
}

__attribute__((noreturn)) void board_power_off(void)
{
    psci_call(PSCI_SYSTEM_OFF);
    panic("PSCI SYSTEM_OFF returned");
}

__attribute__((noreturn)) void board_reset(void)
{
    psci_call(PSCI_SYSTEM_RESET);
    panic("PSCI SYSTEM_RESET returned");
}
