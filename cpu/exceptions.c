/*
 * exceptions.c — what Heniek does when the CPU reports an exception
 *
 * There are two very different cases:
 *
 *   The user program caused it (handle_user_exception, M3):
 *     either it asked for a service with `svc` (a system call), which we
 *     pass to kernel/syscall.c, or it did something forbidden (touched
 *     kernel memory, ran a privileged instruction). Then we report it in
 *     one line and restart the program. The kernel itself is fine.
 *
 *   The kernel caused it (exception_panic):
 *     that's always a bug, so we print a detailed report (a "register
 *     dump") and stop the machine. Halting loudly is much kinder than
 *     carrying on with corrupted state: you get a clear message instead of
 *     a mystery (PRD 0000, principle "Fail loudly"; EXC-2, EXC-3).
 *
 * How to read a dump:
 *   ESR_EL1  *why* it happened. The Exception Class (EC) is decoded to a name.
 *   ELR_EL1  *where*: the address of the instruction that failed. Look it up
 *            with:  llvm-addr2line -e build/qemu-virt/kernel.elf 0x<ELR>
 *   FAR_EL1  for memory faults: the address that was being accessed.
 *
 * Read next: kernel/panic.c, the same idea for errors the kernel detects itself.
 * Reference: Arm ARM, D17.2.37 "ESR_EL1" (the list of Exception Classes).
 */
#include "cpu/exceptions.h"
#include "cpu/cpu.h"
#include "kernel/kernel.h"
#include "kernel/user.h"
#include "drivers/screen.h"

/*
 * Exception Class values we know by name. Anything else is printed as a
 * number only. The full list is in the Arm ARM under ESR_EL1.
 */
const char *exception_class_name(unsigned int exception_class)
{
    switch (exception_class) {
    case 0x00: return "unknown reason / undefined instruction";
    case 0x01: return "WFI or WFE trapped";
    case 0x0e: return "illegal execution state";
    case 0x15: return "SVC (system call)";
    case 0x16: return "HVC (hypervisor call)";
    case 0x17: return "SMC (secure monitor call)";
    case 0x18: return "system register access trapped";
    case 0x20: return "instruction abort from a lower EL";
    case 0x21: return "instruction abort, same EL";
    case 0x22: return "PC alignment fault";
    case 0x24: return "data abort from a lower EL";
    case 0x25: return "data abort, same EL";
    case 0x26: return "SP alignment fault";
    case 0x2f: return "SError (system error)";
    case 0x3c: return "BRK";
    default: return "?";
    }
}

void handle_user_exception(struct trap_frame *frame)
{
    uint64_t esr = read_sysreg(esr_el1);

    if (esr_exception_class(esr) == EC_SVC_AARCH64) {
        syscall_dispatch(frame); /* a system call: kernel/syscall.c */
        return;                  /* back to cpu/usermode.S, which returns to the program */
    }
    /* Anything else is the program breaking the rules. FAR_EL1 holds the
     * address it tried to use (for memory faults). */
    user_program_fault(frame, esr, read_sysreg(far_el1));
}

/* The unmapped page just below the kernel stack (linker.ld). */
extern char __stack_guard_page[], __kernel_stack_bottom[];

/* The 16 vector-table slots, described in words (see the table in vectors.S). */
static const char *const slot_kinds[4] = {"synchronous", "IRQ", "FIQ", "SError"};
static const char *const slot_origins[4] = {
    "current EL, SP_EL0",
    "current EL, SP_ELx",
    "lower EL, 64-bit",
    "lower EL, 32-bit",
};

/* Print all 31 general-purpose registers, three per line. */
static void print_registers(const struct trap_frame *frame)
{
    for (int i = 0; i < 31; i++) {
        kprintf("  x%-2d %016lx%s", i, frame->x[i], (i % 3 == 2) ? "\n" : "");
    }
    kprintf("  sp  %016lx\n", frame->sp);
}

__attribute__((noreturn)) void exception_panic(uint64_t vector_slot, struct trap_frame *frame)
{
    uint64_t esr = read_sysreg(esr_el1);
    uint64_t far = read_sysreg(far_el1);
    unsigned int ec = esr_exception_class(esr);

    screen_set_colour(COLOUR_ERROR); /* red on the screen (SCR-11) */
    kprintf("\n*** KERNEL PANIC: unexpected exception ***\n");
    kprintf("  vector : %s (%s)\n", slot_kinds[vector_slot % 4], slot_origins[vector_slot / 4]);
    kprintf("  ESR_EL1: %016lx  EC=0x%02x (%s)\n", esr, ec, exception_class_name(ec));
    kprintf("  ELR_EL1: %016lx  <- the instruction that caused it\n", frame->elr);
    kprintf("  FAR_EL1: %016lx  <- the address accessed (memory faults only)\n", far);
    if (far >= (uint64_t)__stack_guard_page && far < (uint64_t)__kernel_stack_bottom) {
        /* The unmapped page below the stack (cpu/mmu.c, MMU-7) was touched. */
        kprintf("  (that's the stack guard page: the kernel stack overflowed)\n");
    }
    kprintf("  SPSR   : %016lx\n", frame->spsr);
    print_registers(frame);
    kprintf("System halted.\n");
    halt();
}
