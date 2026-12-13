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

/*
 * Keys taken from the UART or the keyboard before anyone asked for them: the
 * tick does that while a program runs, to look for Ctrl+C among them
 * (console_take_ctrl_c). The rest wait here, in order, for the program.
 */
#define QUEUE_SIZE 64
#define CTRL_C     0x03
static char queue[QUEUE_SIZE];
static int queued;

/* One key straight from the hardware, or -1. */
static int read_hardware(void)
{
    int c = uart_try_getc();
    if (c >= 0) {
        return c;
    }
    usb_poll();
    return hid_getc();
}

int console_try_getc(void)
{
    if (queued > 0) {
        int c = (unsigned char)queue[0];
        queued--;
        for (int i = 0; i < queued; i++) {
            queue[i] = queue[i + 1]; /* move the rest up: a few bytes, rarely */
        }
        return c;
    }
    return read_hardware();
}

int console_getc(void)
{
    int c;
    while ((c = console_try_getc()) < 0) {
        cpu_idle(); /* nothing typed yet: sleep 1 ms, then look again (IDLE-2) */
    }
    return c;
}

int console_key_waiting(void)
{
    usb_poll();
    return queued > 0 || uart_has_input() || hid_key_waiting();
}

int console_take_ctrl_c(void)
{
    int found = 0;
    int c;
    while (queued < QUEUE_SIZE && (c = read_hardware()) >= 0) {
        if (c == CTRL_C) {
            found = 1; /* only this one goes; the keys around it stay */
        } else {
            queue[queued++] = (char)c;
        }
    }
    return found;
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
