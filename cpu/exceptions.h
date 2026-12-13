/*
 * exceptions.h — the saved register set ("trap frame"), shared by the
 *                assembly in cpu/vectors.S and cpu/usermode.S and by C
 *
 * When an exception happens, the assembly code stores every general-purpose
 * register into memory in exactly the layout below, then hands C a pointer
 * to it. Both sides must agree byte for byte, so the layout is described
 * once, here, in two forms: offsets for assembly and a struct for C. The
 * preprocessor defines __ASSEMBLER__ when it's processing a .S file, which is
 * how one header can serve both languages.
 */
#ifndef CPU_EXCEPTIONS_H
#define CPU_EXCEPTIONS_H

/*
 * Layout of a trap frame:
 *   x0 ... x30  31 registers x 8 bytes = 248 bytes, at offsets 0 .. 240
 *   sp          the stack pointer at the moment of the exception
 *   elr         ELR_EL1: where to continue (or the instruction that failed)
 *   spsr        SPSR_EL1: the CPU state at that time (exception level, masks)
 * 34 x 8 = 272 bytes, a multiple of 16 as the stack pointer requires.
 */
#define FRAME_SP   248
#define FRAME_ELR  256
#define FRAME_SPSR 264
#define FRAME_SIZE 272

#ifdef __ASSEMBLER__

/* Store x0..x30 at [sp], two at a time ("stp" = store pair). */
.macro SAVE_X0_TO_X30
    stp     x0, x1, [sp, #0]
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
.endm

/* The reverse: load x0..x30 back from [sp] ("ldp" = load pair). */
.macro RESTORE_X0_TO_X30
    ldp     x0, x1, [sp, #0]
    ldp     x2, x3, [sp, #16]
    ldp     x4, x5, [sp, #32]
    ldp     x6, x7, [sp, #48]
    ldp     x8, x9, [sp, #64]
    ldp     x10, x11, [sp, #80]
    ldp     x12, x13, [sp, #96]
    ldp     x14, x15, [sp, #112]
    ldp     x16, x17, [sp, #128]
    ldp     x18, x19, [sp, #144]
    ldp     x20, x21, [sp, #160]
    ldp     x22, x23, [sp, #176]
    ldp     x24, x25, [sp, #192]
    ldp     x26, x27, [sp, #208]
    ldp     x28, x29, [sp, #224]
    ldr     x30, [sp, #240]
.endm

#else /* C */

#include <stdint.h>

struct trap_frame {
    uint64_t x[31]; /* x0 .. x30 (x30 is the "link register": a return address) */
    uint64_t sp;    /* stack pointer when the exception happened */
    uint64_t elr;   /* ELR_EL1: where to continue, or the instruction that failed */
    uint64_t spsr;  /* SPSR_EL1: saved CPU state (exception level, interrupt masks) */
};

/* Called from vectors.S for anything the kernel can't handle. Never returns. */
__attribute__((noreturn)) void exception_panic(uint64_t vector_slot, struct trap_frame *frame);

/* Called from usermode.S when the user program executes `svc` or faults (M3). */
void handle_user_exception(struct trap_frame *frame);

/* A human-readable name for an Exception Class (ESR_EL1 bits 31:26). */
const char *exception_class_name(unsigned int exception_class);

/* The Exception Level the CPU was at when the frame was saved (SPSR bits 3:2). */
static inline unsigned int frame_exception_level(const struct trap_frame *frame)
{
    return (unsigned int)((frame->spsr >> 2) & 3);
}

#endif /* __ASSEMBLER__ */

#endif /* CPU_EXCEPTIONS_H */
