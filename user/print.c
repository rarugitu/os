/*
 * print.c — printf() for the shell
 *
 * The shell can't call kprintf(): from M3 on it can't reach any kernel
 * function at all. Instead it uses the same formatter (lib/printf.c) with
 * an output function that collects characters in a small buffer and hands
 * them to the kernel with sys_write().
 *
 * Why buffer? From M3 on, every sys_write() is a trip into the kernel and
 * back, which costs far more than storing a byte. Sending 64 characters at
 * a time instead of one makes printing much cheaper.
 *
 * Read next: user/shell.c.
 */
#include <stdarg.h>

#include "user/shell.h"
#include "user/syscalls.h"
#include "lib/printf.h"

#define PRINT_BUFFER_SIZE 64

struct print_buffer {
    char bytes[PRINT_BUFFER_SIZE];
    unsigned long used;
};

/* Send everything collected so far to the console. */
static void flush(struct print_buffer *buffer)
{
    if (buffer->used > 0) {
        sys_write(buffer->bytes, buffer->used);
        buffer->used = 0;
    }
}

/* The "output one character" function we give to the formatter. */
static void buffer_char(char c, void *context)
{
    struct print_buffer *buffer = context;
    buffer->bytes[buffer->used++] = c;
    if (buffer->used == PRINT_BUFFER_SIZE) {
        flush(buffer);
    }
}

void printf(const char *format, ...)
{
    struct print_buffer buffer = {.used = 0};
    va_list args;
    va_start(args, format);
    format_output(buffer_char, &buffer, format, args);
    va_end(args);
    flush(&buffer); /* don't leave the last few characters waiting */
}
