/*
 * psci.c — powering off and rebooting through PSCI firmware calls
 *
 * PSCI, the "Power State Coordination Interface", is a standard way for an
 * ARM operating system to ask the firmware to switch the machine off,
 * reboot it, or start more cores. We put a function number in x0 and
 * execute a special "call the firmware" instruction. Under a hypervisor
 * (QEMU, Parallels) the hypervisor plays the firmware's part.
 *
 * Which instruction to use (the "conduit") depends on the machine, so each
 * PSCI board says it in its header with BOARD_PSCI_USES_SMC:
 *
 *   smc  Secure Monitor Call  QEMU started at EL2; Parallels
 *   hvc  Hypervisor Call      QEMU started at EL1 (plain -M virt)
 *
 * The QEMU virt and Parallels boards both use this file; the Raspberry Pi
 * has no PSCI firmware and uses its watchdog instead (drivers/watchdog.c).
 *
 * Read next: drivers/uart.c.
 * Reference: Arm DEN0022 "Power State Coordination Interface", section 5.
 */
#include <stdint.h>

#include "board/board.h"
#include "kernel/kernel.h"

/* PSCI function numbers (from the PSCI specification, table 5). */
#define PSCI_SYSTEM_OFF   0x84000008U
#define PSCI_SYSTEM_RESET 0x84000009U

/*
 * Ask the firmware to perform a PSCI function. The function number goes in
 * x0; "register ... asm("x0")" tells the compiler to keep the variable in
 * exactly that register. If the call works it never returns.
 */
static void psci_call(uint64_t function)
{
    register uint64_t x0 __asm__("x0") = function;

    if (BOARD_PSCI_USES_SMC) {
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
