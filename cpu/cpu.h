/*
 * cpu.h — small helpers for talking to the AArch64 CPU from C
 *
 * The CPU has many "system registers" that are not ordinary memory: they
 * control the MMU (Memory Management Unit), say which core we are running on,
 * report why an exception happened, and so on. C has no syntax for them, so
 * we use two assembly instructions wrapped in macros:
 *
 *   mrs  x0, REGISTER   "Move to Register from System register"  (read)
 *   msr  REGISTER, x0   "Move to System Register from register"  (write)
 *
 * Everything that touches a system register goes through read_sysreg() and
 * write_sysreg() below, so you can grep for them to find every place where
 * Heniek talks to the CPU directly (PRD 0006 STY-5).
 *
 * Read next: cpu/boot.S, the very first code that runs.
 * Reference: Arm Architecture Reference Manual for A-profile (the "Arm ARM"),
 *            chapter D13 "AArch64 System Register Descriptions".
 */
#ifndef CPU_CPU_H
#define CPU_CPU_H

#include <stdint.h>

/*
 * Read a system register by name, e.g. read_sysreg(mpidr_el1).
 * The "#reg" turns the name into a string that is pasted into the instruction.
 * "volatile" stops the compiler from removing or reordering the read.
 */
#define read_sysreg(reg)                                                                           \
    ({                                                                                             \
        uint64_t _value;                                                                           \
        __asm__ volatile("mrs %0, " #reg : "=r"(_value));                                          \
        _value;                                                                                    \
    })

/* Write a system register by name, e.g. write_sysreg(vbar_el1, address). */
#define write_sysreg(reg, value) __asm__ volatile("msr " #reg ", %0" : : "r"((uint64_t)(value)))

/*
 * Barriers. Modern CPUs run instructions out of order and buffer memory
 * writes. Sometimes we must say "finish everything before going on":
 *
 *   isb  Instruction Synchronization Barrier: later instructions see the
 *        effect of earlier system-register writes (e.g. turning on the MMU).
 *   dsb  Data Synchronization Barrier: all earlier memory accesses are done.
 *        "ish" = for all cores in our "inner shareable" domain.
 */
static inline void isb(void)
{
    __asm__ volatile("isb" : : : "memory");
}

static inline void dsb_ish(void)
{
    __asm__ volatile("dsb ish" : : : "memory");
}

/*
 * Wait For Event: a low-power sleep until "something happens". We use it in
 * loops that halt the CPU forever, so a stopped Heniek doesn't burn 100% of a
 * host core in QEMU.
 */
static inline void wait_for_event(void)
{
    __asm__ volatile("wfe");
}

/* Stop this core forever. */
static inline __attribute__((noreturn)) void halt(void)
{
    for (;;) {
        wait_for_event();
    }
}

/*
 * CurrentEL holds the Exception Level we are running at in bits [3:2].
 * EL0 = user programs, EL1 = the kernel, EL2 = hypervisor, EL3 = firmware.
 */
static inline unsigned int current_el(void)
{
    return (unsigned int)((read_sysreg(CurrentEL) >> 2) & 3);
}

/*
 * ESR_EL1, the Exception Syndrome Register, says *why* an exception happened.
 * Its top 6 bits (31:26) are the Exception Class (EC); for example 0x15 means
 * "an SVC instruction" (a system call) and 0x25 means "data abort" (a bad
 * memory access). The rest (ISS, Instruction Specific Syndrome) holds details.
 */
#define ESR_EC_SHIFT 26
#define ESR_EC_MASK  0x3f

/* Exception Classes Heniek handles specially. */
#define EC_SVC_AARCH64             0x15 /* a system call (`svc`) from 64-bit code */
#define EC_INSTRUCTION_ABORT_LOWER 0x20 /* EL0 fetched code from a forbidden address */
#define EC_DATA_ABORT_LOWER        0x24 /* EL0 read or wrote a forbidden address */

static inline unsigned int esr_exception_class(uint64_t esr)
{
    return (unsigned int)((esr >> ESR_EC_SHIFT) & ESR_EC_MASK);
}

/* Read 32 bits where a device may or may not be (cpu/vectors.S): if nothing
 * answers, the fault is caught and PROBE_NOTHING returned instead of a panic.
 * Only at boot, before any user program runs. */
#define PROBE_NOTHING (~0UL)
uint64_t probe_read32(uint64_t address);

#endif /* CPU_CPU_H */
