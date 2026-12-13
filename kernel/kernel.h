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

/* Send one character to every console: the serial port and the screen (kernel/console.c). */
void console_putc(char c);

/* Make sure what's printed next starts on a line of its own. */
void console_start_line(void);

/* Read one typed character from any console: the serial port or a USB
 * keyboard. console_getc waits; console_try_getc returns -1 if none is
 * waiting. console_key_waiting looks without taking it. */
int console_getc(void);
int console_try_getc(void);
int console_key_waiting(void);

/* The EFI loader's boot info record (kernel/boot_info.c, efi/boot_info.h).
 * boot_info_read() checks and copies it, before the MMU is on; boot_info()
 * returns our copy, or 0 if the kernel wasn't started by the EFI loader. */
struct boot_info;
void boot_info_read(uint64_t address);
const struct boot_info *boot_info(void);

/* Print a message and the caller's address, then stop the machine (EXC-4). */
__attribute__((noreturn)) void panic(const char *format, ...)
    __attribute__((format(printf, 1, 2)));

#endif /* KERNEL_KERNEL_H */
