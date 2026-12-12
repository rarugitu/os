/*
 * exceptions.h — the saved register set ("trap frame") shared by
 *                cpu/vectors.S and cpu/exceptions.c
 *
 * When an exception happens, the assembly in vectors.S stores every
 * general-purpose register into memory in exactly this layout, then hands
 * C a pointer to it. Keep the two in sync: the offsets are also written as
 * FRAME_* constants at the top of vectors.S.
 */
#ifndef CPU_EXCEPTIONS_H
#define CPU_EXCEPTIONS_H

#include <stdint.h>

struct trap_frame {
    uint64_t x[31]; /* x0 .. x30 (x30 is the "link register": a return address) */
    uint64_t sp;    /* stack pointer when the exception happened */
    uint64_t elr;   /* ELR_EL1: address of the instruction that caused it */
    uint64_t spsr;  /* SPSR_EL1: saved CPU state (exception level, interrupt masks) */
};

/* Called from vectors.S for anything the kernel can't handle. Never returns. */
__attribute__((noreturn)) void exception_panic(uint64_t vector_slot, struct trap_frame *frame);

/* A human-readable name for an Exception Class (ESR_EL1 bits 31:26). */
const char *exception_class_name(unsigned int exception_class);

#endif /* CPU_EXCEPTIONS_H */
