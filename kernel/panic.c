/*
 * panic.c — stop the machine when the kernel finds itself in an impossible state
 *
 * A "panic" is the kernel's last resort: something that must never happen
 * did happen (for example, the firmware call to power off returned). Going
 * on could corrupt more state and hide the real problem, so we print what
 * we know and halt (EXC-4).
 *
 * __builtin_return_address(0) asks the compiler for the address we will
 * return to, i.e. just after the call to panic(). Look it up with
 *     llvm-addr2line -e build/qemu-virt/kernel.elf <address>
 * to find the line that panicked.
 *
 * Read next: board/qemu-virt.c.
 */
#include <stdarg.h>
#include <stddef.h>

#include "kernel/kernel.h"
#include "cpu/cpu.h"
#include "drivers/screen.h"
#include "lib/printf.h"

static void panic_output_char(char c, void *context)
{
    (void)context;
    console_putc(c);
}

__attribute__((noreturn)) void panic(const char *format, ...)
{
    void *caller = __builtin_return_address(0);

    screen_set_colour(COLOUR_ERROR); /* red on the screen (SCR-11) */
    kprintf("\n*** KERNEL PANIC: ");
    va_list args;
    va_start(args, format);
    format_output(panic_output_char, NULL, format, args);
    va_end(args);
    kprintf(" ***\n  called from %p\nSystem halted.\n", caller);
    halt();
}
