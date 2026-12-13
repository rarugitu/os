/*
 * usermode.S — crossing the border between the kernel (EL1) and the user
 *              program (EL0), in both directions
 *
 * From M3 on, the shell runs at EL0, the CPU's unprivileged level. There,
 * it can't run privileged instructions, and the MMU stops it from touching
 * kernel memory or devices (see cpu/mmu.c). This file has the only two
 * paths across that border:
 *
 *   kernel -> user   enter_user(): start the user program with `eret`
 *   user -> kernel   user_exception_entry: the CPU jumps here (via the
 *                    vector table) when the program makes a system call
 *                    with `svc`, or when it does something forbidden
 *
 * A "system call", step by step (see also docs/tour.md, chapter 3):
 *   1. The shell puts the call number in x8 and arguments in x0..x5, and
 *      executes `svc #0` (user/syscalls.S).
 *   2. The CPU switches to EL1 and jumps to the vector table's "lower EL,
 *      synchronous" slot, which branches to user_exception_entry below.
 *   3. We save all of the program's registers in a trap frame on the
 *      kernel's stack and call handle_user_exception() in C.
 *   4. C does the work and stores the result in the frame's x0.
 *   5. We restore the registers (now with the result in x0) and `eret`
 *      back to EL0, to the instruction after the `svc`.
 *
 * Read next: kernel/syscall.c, where system calls are carried out.
 * Reference: Arm ARM, D1.10 "Exception entry" and D1.11 "Exception return".
 */
#include "cpu/exceptions.h"

    .section .text

/*
 * enter_user(entry_point, stack_top, state): start running at EL0. Never returns.
 *   x0 = address of the program's first instruction
 *   x1 = top of the program's stack
 *   x2 = its state (SPSR): EL0, and which interrupts are masked
 *        (kernel/user_loader.c)
 */
    .global enter_user
enter_user:
    msr     elr_el1, x0             // where eret will continue
    msr     sp_el0, x1              // the user program's own stack pointer
    msr     spsr_el1, x2            // the state eret will switch to: EL0

    /* Nothing on the kernel stack is needed any more: the next time we
     * enter the kernel, it starts fresh from the top. */
    ldr     x2, =__kernel_stack_top
    mov     sp, x2

    /* Wipe every register, so no kernel values (addresses, data) leak into
     * the user program. x0 starts at 0 too: a tidy, known starting state. */
    mov     x0, xzr
    mov     x1, xzr
    mov     x2, xzr
    mov     x3, xzr
    mov     x4, xzr
    mov     x5, xzr
    mov     x6, xzr
    mov     x7, xzr
    mov     x8, xzr
    mov     x9, xzr
    mov     x10, xzr
    mov     x11, xzr
    mov     x12, xzr
    mov     x13, xzr
    mov     x14, xzr
    mov     x15, xzr
    mov     x16, xzr
    mov     x17, xzr
    mov     x18, xzr
    mov     x19, xzr
    mov     x20, xzr
    mov     x21, xzr
    mov     x22, xzr
    mov     x23, xzr
    mov     x24, xzr
    mov     x25, xzr
    mov     x26, xzr
    mov     x27, xzr
    mov     x28, xzr
    mov     x29, xzr
    mov     x30, xzr
    eret                            // drop to EL0 and jump to entry_point

/*
 * Saving and restoring the program's registers: all of x0..x30, its stack
 * pointer, where it was (ELR) and its state (SPSR), in a trap frame on the
 * kernel's stack (cpu/exceptions.h). The CPU has already switched to EL1 and
 * to the kernel's stack (SP_EL1).
 */
.macro SAVE_USER_FRAME
    sub     sp, sp, #FRAME_SIZE     // room for a trap frame on the kernel stack
    SAVE_X0_TO_X30                  // save the program's registers
    mrs     x0, sp_el0
    str     x0, [sp, #FRAME_SP]     // the program's stack pointer
    mrs     x0, elr_el1
    str     x0, [sp, #FRAME_ELR]    // where the program was
    mrs     x0, spsr_el1
    str     x0, [sp, #FRAME_SPSR]   // the program's CPU state
    mov     x0, sp                  // argument for C: pointer to the trap frame
.endm

/*
 * user_exception_entry: everything the user program does that needs the
 * kernel arrives here (vector slot 8, "lower EL, synchronous"): system
 * calls and faults.
 */
    .global user_exception_entry
user_exception_entry:
    SAVE_USER_FRAME
    bl      handle_user_exception   // C decides what to do (cpu/exceptions.c)
    b       return_to_user

/*
 * user_interrupt_entry: the timer interrupted the program (vector slot 9,
 * "lower EL, IRQ"; PRD 0011 BRK-1). The program didn't ask for this, so it
 * must not notice: every register goes back exactly as it was.
 */
    .global user_interrupt_entry
user_interrupt_entry:
    SAVE_USER_FRAME
    bl      handle_user_interrupt   // look for Ctrl+C (kernel/idle.c)

return_to_user:
    /* Back to the user program, with whatever C left in the frame. */
    ldr     x0, [sp, #FRAME_SP]
    msr     sp_el0, x0
    ldr     x0, [sp, #FRAME_ELR]
    msr     elr_el1, x0
    ldr     x0, [sp, #FRAME_SPSR]
    msr     spsr_el1, x0
    RESTORE_X0_TO_X30               // includes x0: a system call's result
    add     sp, sp, #FRAME_SIZE
    eret                            // return to EL0
