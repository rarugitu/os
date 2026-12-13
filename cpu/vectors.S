/*
 * vectors.S — the exception vector table: where the CPU jumps when
 *             something unusual happens
 *
 * An "exception" on AArch64 is any event that makes the CPU stop what it's
 * doing and jump to the operating system: a crash (reading a bad address,
 * an undefined instruction), a breakpoint, and later in Grazie a system call
 * from a user program. The CPU doesn't call a C function by name; instead
 * it jumps to a fixed offset inside a table whose address is in VBAR_EL1
 * (set by cpu/boot.S).
 *
 * The table has 16 slots of 128 bytes (32 instructions) each. Which slot is
 * used depends on *what* happened and *where* we were (EXC-1):
 *
 *   offset   where the CPU was when it happened          kind of event
 *   0x000    current EL, using SP_EL0 ("EL1t")           sync / IRQ / FIQ / SError
 *   0x200    current EL, using its own SP ("EL1h")       sync / IRQ / FIQ / SError
 *   0x400    a lower EL (e.g. a user program), 64-bit    sync / IRQ / FIQ / SError
 *   0x600    a lower EL, 32-bit                          sync / IRQ / FIQ / SError
 *
 *   sync   = caused by the instruction itself (bad access, brk, svc, ...)
 *   IRQ/FIQ = interrupts from devices (Grazie keeps them masked)
 *   SError = "System Error", an asynchronous hardware error report
 *
 * In this version every slot means "the kernel hit something unexpected",
 * so all 16 slots save the registers and call exception_panic() in
 * cpu/exceptions.c, which prints everything it knows and halts (EXC-2/3).
 *
 * Read next: cpu/exceptions.c.
 * Reference: Arm ARM, D1.10 "Exception entry" and D1.10.2 "Exception vectors".
 */

/*
 * The layout of a saved register set (a "trap frame"). It must match
 * struct trap_frame in cpu/exceptions.h exactly.
 *   x0 ... x30  31 registers x 8 bytes = 248 bytes, at offsets 0 .. 240
 *   sp          the stack pointer at the moment of the exception
 *   elr         ELR_EL1: address of the instruction that caused it
 *   spsr        SPSR_EL1: the CPU state (level, interrupt masks) at that time
 * 34 x 8 = 272 bytes, a multiple of 16 as the stack pointer requires.
 */
.equ FRAME_SP,   248
.equ FRAME_ELR,  256
.equ FRAME_SPSR, 264
.equ FRAME_SIZE, 272

/* The table must start on a 2 KiB boundary: the CPU ignores the low 11 bits
 * of VBAR_EL1. Each of the 16 slots is 128 bytes (32 instructions). */
.equ VECTOR_TABLE_ALIGN, 0x800
.equ VECTOR_SLOT_SIZE, 0x80

/*
 * PANIC_SLOT: the code placed in one vector slot.
 *
 * This is the subtle part: an exception may have been caused by a broken
 * stack (for example a stack overflow). If we pushed registers onto that
 * same stack we would just fault again, forever. So we first switch to a
 * small, separate "panic stack" that is only used here.
 *
 * Switching needs a free register, but every register still holds the
 * crashed program's value, which we want to print. We park two of them in
 * spare system registers first:
 *   TPIDR_EL1  a "thread ID" register the OS may use freely -> holds x0
 *   SP_EL0     the user-mode stack pointer; unused while the kernel
 *              crashes -> holds the old sp
 */
.macro PANIC_SLOT kind
    .balign VECTOR_SLOT_SIZE        // every slot starts on a 128-byte boundary
    msr     tpidr_el1, x0           // save x0 somewhere safe
    mov     x0, sp
    msr     sp_el0, x0              // save the old stack pointer
    adrp    x0, panic_stack_top     // address of the panic stack (page part)
    add     x0, x0, :lo12:panic_stack_top   // ... plus the low 12 bits
    mov     sp, x0                  // now running on the panic stack
    mov     x0, #\kind              // which of the 16 slots we came through
    b       panic_entry
.endm

    .section .text.vectors, "ax"

    .balign VECTOR_TABLE_ALIGN      // see the constant's comment above
    .global exception_vectors
exception_vectors:
    /* 0x000: current EL with SP_EL0. Grazie's kernel never runs like this. */
    PANIC_SLOT 0                    // synchronous
    PANIC_SLOT 1                    // IRQ
    PANIC_SLOT 2                    // FIQ
    PANIC_SLOT 3                    // SError
    /* 0x200: current EL with SP_EL1: the kernel itself went wrong. */
    PANIC_SLOT 4
    PANIC_SLOT 5
    PANIC_SLOT 6
    PANIC_SLOT 7
    /* 0x400: from a lower EL in 64-bit mode. Not used before M3. */
    PANIC_SLOT 8
    PANIC_SLOT 9
    PANIC_SLOT 10
    PANIC_SLOT 11
    /* 0x600: from a lower EL in 32-bit mode. Grazie never runs 32-bit code. */
    PANIC_SLOT 12
    PANIC_SLOT 13
    PANIC_SLOT 14
    PANIC_SLOT 15

/*
 * panic_entry: build a trap frame on the panic stack and call
 *     exception_panic(kind, frame)
 * On entry: x0 = slot number, TPIDR_EL1 = original x0, SP_EL0 = original sp.
 * All other registers still hold their values from the moment of the crash.
 */
panic_entry:
    sub     sp, sp, #FRAME_SIZE     // make room for the frame
    stp     x0, x1, [sp, #0]        // stp = "store pair": two registers at once
    stp     x2, x3, [sp, #16]
    stp     x4, x5, [sp, #32]
    stp     x6, x7, [sp, #48]
    stp     x8, x9, [sp, #64]
    stp     x10, x11, [sp, #80]
    stp     x12, x13, [sp, #96]
    stp     x14, x15, [sp, #112]
    stp     x16, x17, [sp, #128]
    stp     x18, x19, [sp, #144]
    stp     x20, x21, [sp, #160]
    stp     x22, x23, [sp, #176]
    stp     x24, x25, [sp, #192]
    stp     x26, x27, [sp, #208]
    stp     x28, x29, [sp, #224]
    str     x30, [sp, #240]
    mrs     x1, tpidr_el1           // the real x0 we parked earlier...
    str     x1, [sp, #0]            // ...overwrites the slot number in the frame
    mrs     x1, sp_el0              // the real sp at the time of the crash
    str     x1, [sp, #FRAME_SP]
    mrs     x1, elr_el1             // where it happened
    str     x1, [sp, #FRAME_ELR]
    mrs     x1, spsr_el1            // CPU state at that moment
    str     x1, [sp, #FRAME_SPSR]
    mov     x1, sp                  // 2nd argument: pointer to the frame
    bl      exception_panic         // 1st argument (x0) is still the slot number
    b       .                       // exception_panic never returns

/*
 * The panic stack: 4 KiB that nothing else uses. It lives in .bss, so it
 * costs no space in the kernel image file.
 */
    .section .bss
    .balign 16
panic_stack:
    .skip   4096
panic_stack_top:
