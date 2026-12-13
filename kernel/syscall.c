/*
 * syscall.c — the services the kernel offers to the shell
 *
 * In M2 the shell runs inside the kernel, so "making a system call" is
 * just calling one of these functions. They are still written as if the
 * caller were a separate program: the shell only ever uses this small set
 * of services, declared in user/syscalls.h, with numbers and structures
 * from kernel/syscall_abi.h. In M3 they move behind the `svc` instruction
 * and the kernel starts checking every pointer it receives (PRD 0005).
 *
 * Read next: user/shell.c, the program that uses these.
 */
#include <stdint.h>

#include "kernel/kernel.h"
#include "kernel/syscall_abi.h"
#include "board/board.h"
#include "cpu/cpu.h"
#include "drivers/uart.h"
/* In M2 the kernel provides the shell's sys_*() functions itself; including
 * their declarations lets the compiler check that both sides agree. */
#include "user/syscalls.h"

/* Linker-script symbols: their *addresses* are what we want (see linker.ld). */
extern char __kernel_start[], __kernel_end[];

#define NANOSECONDS_PER_SECOND 1000000000ULL

long sys_write(const void *buffer, unsigned long length)
{
    const char *bytes = buffer;
    for (unsigned long i = 0; i < length; i++) {
        uart_putc(bytes[i]);
    }
    return (long)length;
}

/* Wait for the first byte, then take whatever else has already arrived (SYS-3). */
long sys_read(void *buffer, unsigned long length)
{
    char *bytes = buffer;
    unsigned long count = 0;

    if (length == 0) {
        return 0;
    }
    bytes[count++] = (char)uart_getc();
    while (count < length) {
        int c = uart_try_getc();
        if (c < 0) {
            break; /* nothing more waiting */
        }
        bytes[count++] = (char)c;
    }
    return (long)count;
}

/*
 * The system counter (CNTPCT_EL0) counts "ticks" at CNTFRQ_EL0 ticks per
 * second. To turn ticks into nanoseconds without overflowing 64 bits, we
 * split the count into whole seconds and the remainder first:
 *     ticks * 1e9 / frequency  could overflow after a few minutes, but
 *     seconds * 1e9 + remainder * 1e9 / frequency  never will.
 */
uint64_t sys_uptime(void)
{
    uint64_t ticks = read_sysreg(cntpct_el0) - kernel_boot_ticks;
    uint64_t frequency = read_sysreg(cntfrq_el0);
    uint64_t seconds = ticks / frequency;
    uint64_t remainder = ticks % frequency;
    return seconds * NANOSECONDS_PER_SECOND + remainder * NANOSECONDS_PER_SECOND / frequency;
}

long sys_info(struct system_info *info)
{
    info->midr = read_sysreg(midr_el1);
    info->timer_hz = read_sysreg(cntfrq_el0);
    info->kernel_base = (uint64_t)__kernel_start;
    info->kernel_size = (uint64_t)(__kernel_end - __kernel_start);
    info->user_base = 0; /* no separate user program yet (M3) */
    info->user_size = 0;
    info->caller_el = current_el(); /* in M2 the shell runs at the kernel's level */
    info->kernel_el = current_el();
    return 0;
}

long sys_power(int operation)
{
    if (operation == POWER_OFF) {
        board_power_off();
    }
    if (operation == POWER_REBOOT) {
        board_reset();
    }
    return ERROR_INVALID;
}
