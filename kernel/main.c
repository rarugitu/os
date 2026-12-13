/*
 * main.c — kmain(), the first C function, and the order in which Grazie starts
 *
 * cpu/boot.S has done the minimum needed to run C (a stack, zeroed .bss,
 * EL1, exception vectors) and calls kmain() with the Exception Level we
 * were started at. From here on, everything is C.
 *
 * The start-up order:
 *   1. start the board's devices (the UART),
 *   2. print a banner,
 *   3. build the page tables and turn on the MMU (cpu/mmu.c), which
 *      separates kernel memory from user memory,
 *   4. optionally run a crash test (KERNEL_TEST=..., for `make test`),
 *   5. load the shell into user memory and start it at EL0
 *      (kernel/user_loader.c). That never returns: from now on the kernel
 *      only runs when the shell makes a system call or breaks a rule.
 *
 * Read next: board/qemu-virt.c (board_init), drivers/uart.c, cpu/mmu.c,
 *            then kernel/user_loader.c.
 */
#include <stdint.h>

#include "kernel/kernel.h"
#include "board/board.h"
#include "cpu/cpu.h"
#include "cpu/mmu.h"
#include "kernel/user.h"

/* Facts recorded at boot, used elsewhere (declared in kernel/kernel.h). */
unsigned int kernel_boot_el;
uint64_t kernel_boot_ticks;

/*
 * GRAZIE_VERSION is the git commit we were built from, passed in by the
 * Makefile (BLD-4). The fallback is for builds outside a git checkout.
 */
#ifndef GRAZIE_VERSION
#define GRAZIE_VERSION "unknown"
#endif

/*
 * Crash tests, compiled in only for test builds (make KERNEL_TEST=...).
 * They prove that exceptions are caught and reported (PRD 0001 acceptance
 * criteria 2 and 3) instead of hanging silently.
 */
#if defined(KERNEL_TEST_STACK)
/* Calls itself with 256 bytes of stack each time, until the stack runs into
 * the unmapped guard page below it (PRD 0005 MMU-7). "volatile" stops the
 * compiler from optimizing the recursion away; "stop" is never set. */
static volatile int stop;
static int use_up_the_stack(int depth)
{
    volatile char space[256];
    space[0] = (char)depth;
    if (stop) {
        return space[0];
    }
    return use_up_the_stack(depth + 1) + space[0];
}
#endif

static void run_kernel_test(void)
{
#if defined(KERNEL_TEST_BRK)
    kprintf("KERNEL_TEST: executing a breakpoint instruction (brk)\n");
    __asm__ volatile("brk #0");
#elif defined(KERNEL_TEST_ABORT)
    kprintf("KERNEL_TEST: reading an address with nothing behind it\n");
    volatile uint32_t *nowhere = (volatile uint32_t *)BOARD_UNMAPPED_ADDRESS;
    kprintf("read %x\n", *nowhere);
#elif defined(KERNEL_TEST_STACK)
    kprintf("KERNEL_TEST: recursing until the stack overflows into the guard page\n");
    kprintf("result %d\n", use_up_the_stack(0));
#endif
}

void kmain(unsigned int boot_el)
{
    kernel_boot_el = boot_el;
    /* CNTPCT_EL0 is the system counter: it ticks at a fixed rate
     * (CNTFRQ_EL0 ticks per second) from power-on. Remember where we started. */
    kernel_boot_ticks = read_sysreg(cntpct_el0);

    board_init();

    /* The banner: version, the level we run at, and the timer frequency (BOOT-8). */
    kprintf("Grazie %s (EL%u, timer %lu Hz)\n", GRAZIE_VERSION, current_el(),
            read_sysreg(cntfrq_el0));
    if (boot_el != current_el()) {
        kprintf("(started at EL%u, dropped to EL%u)\n", boot_el, current_el());
    }

    mmu_init();
    kprintf("MMU on: kernel memory is protected from user programs.\n");

    run_kernel_test();

    user_program_start();
}
