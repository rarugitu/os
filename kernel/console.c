/*
 * console.c — kprintf(): the kernel's printf
 *
 * Connects the general-purpose formatter in lib/printf.c to the UART:
 * every character the formatter produces is passed to uart_putc().
 * ("k" for kernel: it's the kernel's own print function, separate from the
 * shell's printf, which has to go through system calls from M3 on.)
 *
 * Read next: kernel/panic.c.
 */
#include <stdarg.h>
#include <stddef.h>

#include "kernel/kernel.h"
#include "drivers/uart.h"
#include "lib/printf.h"

/* The "output one character" function we give to the formatter. */
static void console_output_char(char c, void *context)
{
    (void)context; /* not needed: there is only one console */
    uart_putc(c);
}

void kprintf(const char *format, ...)
{
    va_list args;
    va_start(args, format); /* start reading the "..." arguments */
    format_output(console_output_char, NULL, format, args);
    va_end(args);
}
