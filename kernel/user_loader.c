/*
 * user_loader.c — putting the shell into user memory, starting it, and
 *                 starting it again after it exits or crashes
 *
 * Where does the shell come from? It's built as a separate program
 * (build/<board>/user.elf, linked at the user memory address by
 * user/user.ld), turned into raw bytes (user.bin), and those bytes are
 * glued into the kernel image by kernel/user_image.S. So when Heniek
 * boots, the shell is already in memory, just not in the right place.
 *
 * Starting it (USR-3):
 *   1. wipe the whole 2 MiB user area, so nothing from a previous run (or
 *      from the kernel) is left behind, and the program's .bss is zero,
 *   2. copy the program's bytes to the start of the area,
 *   3. make sure the CPU will fetch the new instructions (cache maintenance),
 *   4. jump to it at EL0 with its stack at the top of the area.
 *
 * If the program breaks a rule or exits, we print one line and do it all
 * again (USR-4). The kernel never trusts anything the program left behind.
 *
 * Read next: cpu/usermode.S (enter_user), then user/start.S.
 */
#include <stdint.h>

#include "kernel/kernel.h"
#include "kernel/user.h"
#include "cpu/cpu.h"
#include "cpu/exceptions.h"
#include "cpu/mmu.h"
#include "drivers/screen.h"
#include "lib/string.h"

/* Defined in kernel/user_image.S: the shell's bytes, inside the kernel image. */
extern const char user_image_start[], user_image_end[];
/* Defined in linker.ld: where user memory starts. */
extern char __user_base[];

/* In cpu/usermode.S. */
__attribute__((noreturn)) void enter_user(uint64_t entry_point, uint64_t stack_top,
                                          uint64_t state);

/* The program's state (SPSR) as it starts: bits [3:0] = 0 means EL0, and
 * bits [9:6] are the masks D, A, I, F. With a working GIC, I (the IRQ mask)
 * is clear, so the 10 ms tick can interrupt the program (PRD 0011 BRK-1). */
#define SPSR_EL0_MASKED   0x3c0 /* every interrupt masked */
#define SPSR_EL0_TICKING  0x340 /* everything but IRQs masked */

__attribute__((noreturn)) void user_program_start(void)
{
    char *base = __user_base;
    uint64_t size = (uint64_t)(user_image_end - user_image_start);

    if (size > USER_MEMORY_SIZE / 2) {
        panic("the user program (%lu bytes) is too big for user memory", size);
    }
    memset(base, 0, USER_MEMORY_SIZE);           /* 1. a clean slate */
    memcpy(base, user_image_start, size);        /* 2. load the program */
    sync_instruction_cache(base, size);          /* 3. see cpu/mmu.c */
    idle_user_tick();                            /* 4. the tick, for Ctrl+C */
    enter_user((uint64_t)base,                   /* 5. its first instruction... */
               (uint64_t)base + USER_MEMORY_SIZE, /* ...its stack, at the top */
               idle_can_sleep() ? SPSR_EL0_TICKING : SPSR_EL0_MASKED);
}

__attribute__((noreturn)) void user_program_stopped(void)
{
    kprintf("\n[stopped by Ctrl+C]\n");
    user_program_start();
}

__attribute__((noreturn)) void user_program_exited(int code)
{
    kprintf("[user exited: %d]\n", code);
    user_program_start();
}

__attribute__((noreturn)) void user_program_fault(const struct trap_frame *frame, uint64_t esr,
                                                  uint64_t fault_address)
{
    unsigned int ec = esr_exception_class(esr);

    /* FAR_EL1 only means something for memory faults; otherwise it holds
     * whatever an earlier fault left there, so we print "-" instead. */
    screen_set_colour(COLOUR_WARNING); /* yellow on the screen (SCR-11) */
    kprintf("\n[user fault: EC=0x%02x (%s) FAR=", ec, exception_class_name(ec));
    if (ec == EC_INSTRUCTION_ABORT_LOWER || ec == EC_DATA_ABORT_LOWER) {
        kprintf("%lx", fault_address);
    } else {
        kprintf("-");
    }
    kprintf(" ELR=%lx]\n", frame->elr);
    kprintf("[the kernel is fine; restarting the shell]\n");
    screen_set_colour(COLOUR_NORMAL);
    user_program_start();
}
