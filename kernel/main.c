/*
 * main.c — kmain(), the first C function, and the order in which Heniek starts
 *
 * cpu/boot.S has done the minimum needed to run C (a stack, zeroed .bss,
 * EL1, exception vectors) and calls kmain() with the Exception Level we
 * were started at. From here on, everything is C.
 *
 * The start-up order:
 *   1. start the board's devices (the UART),
 *   2. read the EFI loader's boot info record, if it left one, and find the
 *      screen (drivers/screen.c): from here on, output appears on both,
 *   3. print a banner, and what screen we got,
 *   4. find the USB controller on PCI Express (drivers/usb.c) and the
 *      interrupt controller (drivers/gic.c, so the CPU can sleep when idle),
 *      build the page tables and turn on the MMU (cpu/mmu.c), which separates
 *      kernel memory from user memory, then start USB: keyboards and mice,
 *   5. optionally run a crash test (KERNEL_TEST=..., for `make test`),
 *   6. load the shell into user memory and start it at EL0
 *      (kernel/user_loader.c). That never returns: from now on the kernel
 *      only runs when the shell makes a system call or breaks a rule, or
 *      when the timer ticks (kernel/idle.c).
 *
 * Read next: board/qemu-virt.c (board_init), drivers/uart.c, drivers/screen.c,
 *            cpu/mmu.c, drivers/usb.c, then kernel/user_loader.c.
 */
#include <stdint.h>

#include "kernel/kernel.h"
#include "board/board.h"
#include "cpu/cpu.h"
#include "cpu/mmu.h"
#include "kernel/user.h"
#include "drivers/screen.h"
#include "drivers/usb.h"

/* Facts recorded at boot, used elsewhere (declared in kernel/kernel.h). */
unsigned int kernel_boot_el;
uint64_t kernel_boot_ticks;

/*
 * HENIEK_VERSION is the git commit we were built from, passed in by the
 * Makefile (BLD-4). The fallback is for builds outside a git checkout.
 */
#ifndef HENIEK_VERSION
#define HENIEK_VERSION "unknown"
#endif

/*
 * Crash tests, compiled in only for test builds (make KERNEL_TEST=...).
 * They prove that exceptions are caught and reported (PRD 0001 acceptance
 * criteria 2 and 3) instead of hanging silently.
 */
#if defined(KERNEL_TEST_HIDPARSE)
void run_hidparse_test(void);
#endif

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
#elif defined(KERNEL_TEST_HIDPARSE)
    run_hidparse_test(); /* tests/hidparse.c */
#endif
}

void kmain(unsigned int boot_el, uint64_t boot_info_address)
{
    kernel_boot_el = boot_el;
    /* CNTPCT_EL0 is the system counter: it ticks at a fixed rate
     * (CNTFRQ_EL0 ticks per second) from power-on. Remember where we started. */
    kernel_boot_ticks = read_sysreg(cntpct_el0);

    board_init();
    /* Both before the MMU is on: the boot info page won't be mapped then,
     * and the screen's framebuffer must be known to build the page tables. */
    boot_info_read(boot_info_address);
    screen_init();

    /* The banner: version, the level we run at, and the timer frequency (BOOT-8). */
    screen_set_colour(COLOUR_BANNER);
    kprintf("Heniek %s (EL%u, timer %lu Hz)\n", HENIEK_VERSION, current_el(),
            read_sysreg(cntfrq_el0));
    screen_set_colour(COLOUR_NORMAL);
    if (boot_el != current_el()) {
        kprintf("(started at EL%u, dropped to EL%u)\n", boot_el, current_el());
    }
    screen_print_status();

    /* Also before the MMU: PCI configuration space isn't mapped either. This
     * adds the USB controller's registers to what the page tables will map. */
    usb_find_controller();
    idle_init(); /* the GIC: also before the MMU, which maps what it needs */

    uint64_t framebuffer_base, framebuffer_size;
    screen_memory(&framebuffer_base, &framebuffer_size);
    if (framebuffer_size != 0) {
        mmu_add_region(framebuffer_base, framebuffer_size, MMU_FRAMEBUFFER);
    }
    mmu_init();
    kprintf("MMU on: kernel memory is protected from user programs.\n");
    usb_init();

    run_kernel_test();

    user_program_start();
}
