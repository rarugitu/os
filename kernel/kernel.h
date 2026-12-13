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

/* For the tick (kernel/idle.c): was Ctrl+C typed? Takes only the Ctrl+C;
 * other keys typed meanwhile stay queued for the program (PRD 0011 BRK-2). */
int console_take_ctrl_c(void);

/* Sleeping while waiting (kernel/idle.c, PRD 0011). idle_init finds the
 * interrupt controller, before the MMU is on. cpu_idle sleeps for up to 1 ms
 * if it can, and returns at once if not. idle_user_tick sets the timer for
 * the 10 ms tick that lets Ctrl+C stop a user program. idle_permille: how
 * much of the time since boot was spent asleep, in tenths of a percent. */
void idle_init(void);
int idle_can_sleep(void);
void cpu_idle(void);
void idle_user_tick(void);
uint32_t idle_permille(void);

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
