/*
 * kernel.h — things every part of the kernel may use
 *
 * kprintf() for messages, panic() for "this must never happen", and a few
 * facts recorded at boot.
 */
#ifndef KERNEL_KERNEL_H
#define KERNEL_KERNEL_H

#include <stdint.h>

/* The Exception Level we were started at (1 or 2), as found by cpu/boot.S. */
extern unsigned int kernel_boot_el;

/* The value of the system timer's counter at boot, for `uptime`. */
extern uint64_t kernel_boot_ticks;

/* Formatted output to the serial console (see lib/printf.h for the formats). */
void kprintf(const char *format, ...) __attribute__((format(printf, 1, 2)));

/* Print a message and the caller's address, then stop the machine (EXC-4). */
__attribute__((noreturn)) void panic(const char *format, ...)
    __attribute__((format(printf, 1, 2)));

#endif /* KERNEL_KERNEL_H */
