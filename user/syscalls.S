/*
 * syscalls.S — the shell's doorway into the kernel: system-call stubs
 *
 * Each sys_*() function the shell calls (declared in user/syscalls.h) is
 * three instructions:
 *
 *     mov  x8, #NUMBER   which service we want (numbers: kernel/syscall_abi.h)
 *     svc  #0            "SuperVisor Call": switch to EL1 and enter the kernel
 *     ret                back to the caller, with the result in x0
 *
 * The arguments are already in the right registers: the C calling
 * convention puts the first arguments in x0, x1, ..., which is exactly
 * where the kernel looks for them. The kernel carries out the request
 * (kernel/syscall.c) and returns to the instruction after `svc`, with its
 * answer in x0, which is also where C expects a function's return value.
 *
 * Read next: cpu/usermode.S, what happens on the kernel side of `svc`.
 */
#include "kernel/syscall_abi.h"

/* SYSCALL name, number: define one stub function. */
.macro SYSCALL name, number
    .global \name
    .type   \name, %function
\name:
    mov     x8, #\number
    svc     #0
    ret
.endm

    .section .text

    SYSCALL sys_exit,    SYSCALL_EXIT
    SYSCALL sys_write,   SYSCALL_WRITE
    SYSCALL sys_read,    SYSCALL_READ
    SYSCALL sys_uptime,  SYSCALL_UPTIME
    SYSCALL sys_info,    SYSCALL_SYSINFO
    SYSCALL sys_power,   SYSCALL_POWER
    SYSCALL sys_mouse,   SYSCALL_MOUSE

/*
 * sys_call(number, arg0, arg1): make *any* system call, even one that
 * doesn't exist. Used by the `sctest` command to check that the kernel
 * rejects bad requests. Our arguments arrive in x0, x1, x2, so we shift
 * them into place first.
 */
    .global sys_call
    .type   sys_call, %function
sys_call:
    mov     x8, x0                  // the call number
    mov     x0, x1                  // first argument
    mov     x1, x2                  // second argument
    svc     #0
    ret
