/*
 * syscalls.h — how the shell asks the kernel to do things
 *
 * The shell runs at EL0 and can't touch hardware or kernel memory. To print
 * a character, read a key, check the time or switch the machine off, it
 * calls one of these functions. Each is a tiny assembly stub
 * (user/syscalls.S) that executes `svc`, the "supervisor call"
 * instruction, to ask the kernel (kernel/syscall.c).
 *
 * (In M2, when the shell still lived inside the kernel, these were plain C
 * functions. The shell's code didn't have to change when they became real
 * system calls: that's the point of a narrow interface.)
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

/* Fill in *state: the mouse pointer, and whether a key waits. Returns 0, or a negative error. */
long sys_mouse(struct mouse_state *state);

/* End the program. The kernel reports the code and starts the shell again. */
__attribute__((noreturn)) void sys_exit(int code);

/* Make any system call by number, valid or not. For testing the kernel's checks. */
long sys_call(long number, uint64_t arg0, uint64_t arg1);

#endif /* USER_SYSCALLS_H */
