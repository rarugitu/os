/*
 * start.S — where the shell program begins
 *
 * The kernel jumps here, at EL0, with the stack pointer already set to the
 * top of user memory and every register zeroed (cpu/usermode.S). In C
 * programs on a normal OS this job belongs to "crt0" (C RunTime zero): get
 * things ready, call main(), and exit when main() returns. Ours is tiny,
 * because the kernel already zeroed .bss for us (kernel/user_loader.c).
 *
 * user/user.ld puts this code first, at the very start of user memory,
 * which is exactly where the kernel jumps.
 *
 * Read next: user/syscalls.S, how the shell calls the kernel.
 */
#include "kernel/syscall_abi.h"

    .section .text.start, "ax"
    .global _user_start
_user_start:
    bl      shell_main              // run the shell (it normally never returns)
    mov     x0, #0                  // if it does: exit code 0...
    mov     x8, #SYSCALL_EXIT       // ...system call "exit"...
    svc     #0                      // ...ask the kernel
    b       .                       // (exit never returns; just in case, stop here)
