/*
 * syscalls.h — how the shell asks the kernel to do things
 *
 * The shell never touches hardware directly. To print a character, read a
 * key, check the time or switch the machine off, it calls one of these
 * functions. That narrow interface is what lets the shell move from inside
 * the kernel (M2) to an isolated user-mode program (M3) without changing:
 *
 *   M2: these are ordinary C functions inside the kernel (kernel/syscall.c).
 *   M3: these are tiny assembly stubs (user/syscalls.S) that execute `svc`,
 *       the "supervisor call" instruction, to enter the kernel.
 */
#ifndef USER_SYSCALLS_H
#define USER_SYSCALLS_H

#include <stdint.h>

#include "kernel/syscall_abi.h"

/* Write "length" bytes to the console. Returns the number written, or a negative error. */
long sys_write(const void *buffer, unsigned long length);

/* Wait for at least one byte from the console; returns how many were read (up to "length"). */
long sys_read(void *buffer, unsigned long length);

/* Nanoseconds since the machine started. */
uint64_t sys_uptime(void);

/* Fill in *info with facts about the system. Returns 0, or a negative error. */
long sys_info(struct system_info *info);

/* POWER_OFF or POWER_REBOOT. Only returns if it failed. */
long sys_power(int operation);

#endif /* USER_SYSCALLS_H */
