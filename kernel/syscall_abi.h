/*
 * syscall_abi.h — the contract between the kernel and user programs
 *
 * An "ABI" (Application Binary Interface) is an agreement about how two
 * separately built programs talk to each other: which numbers mean what,
 * and how structures are laid out in memory. This file is that agreement
 * between Heniek's kernel and the shell. It's the ONLY kernel header that
 * user code (user/) may include, and it contains only plain definitions:
 * no kernel functions or variables.
 *
 * The shell is a separate user-mode program. It reaches the kernel with
 * the `svc` instruction: the call number goes in register x8, arguments in
 * x0..x5, and the result comes back in x0 (PRD 0005).
 *
 * This header is also included by assembly (user/syscalls.S), which only
 * understands the #defines, so the C struct is hidden from it.
 */
#ifndef KERNEL_SYSCALL_ABI_H
#define KERNEL_SYSCALL_ABI_H

/* System-call numbers (PRD 0005, SYS-1 .. SYS-6). */
#define SYSCALL_EXIT    0
#define SYSCALL_WRITE   1
#define SYSCALL_READ    2
#define SYSCALL_UPTIME  3
#define SYSCALL_SYSINFO 4
#define SYSCALL_POWER   5
#define SYSCALL_MOUSE   6 /* PRD 0010 HID-5 */

/* Error codes: system calls return a negative number when they fail. */
#define ERROR_FAULT   (-1) /* a pointer argument points outside the program's memory */
#define ERROR_INVALID (-2) /* an argument has an invalid value */
#define ERROR_NOSYS   (-3) /* no system call with that number exists */

/* Operations for the power system call. */
#define POWER_OFF    0
#define POWER_REBOOT 1

#ifndef __ASSEMBLER__
#include <stdint.h>

/* What the sysinfo system call reports, for the shell's `info` command. */
struct system_info {
    uint64_t midr;          /* MIDR_EL1: which CPU model this is */
    uint64_t timer_hz;      /* system counter frequency (CNTFRQ_EL0) */
    uint64_t kernel_base;   /* where the kernel image starts in memory */
    uint64_t kernel_size;   /* memory used by the kernel: code, data and stacks, in bytes */
    uint64_t user_base;     /* where the user program lives */
    uint64_t user_size;     /* size of the user program's memory area */
    uint64_t uart_base;     /* address of the serial port's registers (kernel-only!) */
    uint32_t caller_el;     /* Exception Level of the program asking */
    uint32_t kernel_el;     /* Exception Level of the kernel */
    uint32_t screen_width;  /* the screen in pixels (32 bits each), or 0 if none */
    uint32_t screen_height;
    uint32_t screen_columns; /* the screen in characters */
    uint32_t screen_rows;
    uint32_t sleeps;        /* 1 if the CPU sleeps when idle (PRD 0011), 0 if it polls */
    uint32_t idle_permille; /* time asleep since boot, in tenths of a percent */
};

/* What mouse(state) fills in (PRD 0010 HID-5). */
struct mouse_state {
    int32_t x, y;         /* the pointer, in screen pixels (0, 0 is top left) */
    uint32_t buttons;     /* bit 0 left, bit 1 right, bit 2 middle: 1 = held */
    uint32_t present;     /* 1 if a mouse or tablet is plugged in */
    uint32_t key_waiting; /* 1 if a key was typed and not read yet */
};
#endif /* __ASSEMBLER__ */

#endif /* KERNEL_SYSCALL_ABI_H */
