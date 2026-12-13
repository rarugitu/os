/*
 * console.c — kprintf(): the kernel's printf, on every console
 *
 * Connects the general-purpose formatter in lib/printf.c to the consoles:
 * every character goes to the serial port (uart_putc) and to the screen
 * (screen_putc), so both always show the same text (PRD 0009 SCR-5). On a
 * machine without a screen, screen_putc does nothing.
 * ("k" for kernel: it's the kernel's own print function, separate from the
 * shell's printf, which has to go through system calls from M3 on.)
 *
 * Read next: kernel/panic.c.
 */
#include <stdarg.h>
#include <stddef.h>

#include "kernel/kernel.h"
#include "drivers/screen.h"
#include "drivers/uart.h"
#include "lib/printf.h"

void console_putc(char c)
{
    uart_putc(c);
    screen_putc(c);
}

/* The "output one character" function we give to the formatter. */
static void console_output_char(char c, void *context)
{
    (void)context; /* not needed: console_putc already knows where to send it */
    console_putc(c);
}

void kprintf(const char *format, ...)
{
    va_list args;
    va_start(args, format); /* start reading the "..." arguments */
    format_output(console_output_char, NULL, format, args);
    va_end(args);
}
