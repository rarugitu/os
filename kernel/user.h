/*
 * user.h — the kernel's side of running a user program (M3)
 *
 * Starting, restarting and serving the shell, which runs at EL0:
 *   kernel/user_loader.c  loads the program and restarts it when it ends or faults
 *   kernel/syscall.c      carries out its system calls
 *   kernel/uaccess.c      safely reads and writes its memory
 */
#ifndef KERNEL_USER_H
#define KERNEL_USER_H

#include <stdbool.h>
#include <stdint.h>

#include "cpu/exceptions.h"

/* Load the shell into user memory and jump to it at EL0. Never returns. */
__attribute__((noreturn)) void user_program_start(void);

/* The program called exit(code): report it and start it again. Never returns. */
__attribute__((noreturn)) void user_program_exited(int code);

/* Ctrl+C stopped the program (PRD 0011 BRK-2): report it and start it again. */
__attribute__((noreturn)) void user_program_stopped(void);

/* The timer interrupted the program (cpu/usermode.S, kernel/idle.c). */
void handle_user_interrupt(struct trap_frame *frame);

/* The program broke the rules: report it and start it again. Never returns. */
__attribute__((noreturn)) void user_program_fault(const struct trap_frame *frame, uint64_t esr,
                                                  uint64_t fault_address);

/* Carry out the system call described by the frame; the result goes in frame->x[0]. */
void syscall_dispatch(struct trap_frame *frame);

/* Is [address, address + length) entirely inside the user program's memory? (CHK-1) */
bool user_range_ok(uint64_t address, uint64_t length);

/* Copy between kernel and user memory, checking the user range first (CHK-2).
 * Both return 0 on success or ERROR_FAULT. */
long copy_from_user(void *kernel_destination, uint64_t user_source, uint64_t length);
long copy_to_user(uint64_t user_destination, const void *kernel_source, uint64_t length);

#endif /* KERNEL_USER_H */
