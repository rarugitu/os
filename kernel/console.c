/*
 * console.c — kprintf(): the kernel's printf, on every console; and input
 *
 * Connects the general-purpose formatter in lib/printf.c to the consoles:
 * every character goes to the serial port (uart_putc) and to the screen
 * (screen_putc), so both always show the same text (PRD 0009 SCR-5). On a
 * machine without a screen, screen_putc does nothing.
 *
 * Input comes from the serial port and from USB keyboards, whichever has
 * something (PRD 0010 HID-1). Heniek has no interrupts, so waiting for a key
 * means asking both, over and over; usb_poll() also handles the USB
 * controller's news (devices plugged in, mouse moves) while we wait.
 * ("k" for kernel: it's the kernel's own print function, separate from the
 * shell's printf, which has to go through system calls from M3 on.)
 *
 * Read next: kernel/panic.c.
 */
#include <stdarg.h>
#include <stddef.h>

#include "kernel/kernel.h"
#include "drivers/hid.h"
#include "drivers/screen.h"
#include "drivers/uart.h"
#include "drivers/usb.h"
#include "lib/printf.h"

static int at_line_start = 1; /* was the last character a '\n'? */

void console_putc(char c)
{
    uart_putc(c);
    screen_putc(c);
    at_line_start = c == '\n';
}

void console_start_line(void)
{
    if (!at_line_start) {
        console_putc('\n'); /* e.g. after the shell's "> " prompt */
    }
}

int console_try_getc(void)
{
    int c = uart_try_getc();
    if (c >= 0) {
        return c;
    }
    usb_poll();
    return hid_getc();
}

int console_getc(void)
{
    int c;
    while ((c = console_try_getc()) < 0) {
        /* nothing typed yet: keep asking */
    }
    return c;
}

int console_key_waiting(void)
{
    usb_poll();
    return uart_has_input() || hid_key_waiting();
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
