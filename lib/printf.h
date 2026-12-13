/*
 * printf.h — formatted output, shared by the kernel and the shell
 *
 * The real printf() lives in a C library, which Grazie doesn't have. This
 * is a small home-made version. It doesn't know where text should *go*:
 * you pass it a function that outputs one character. The kernel passes one
 * that writes to the UART (kernel/console.c); the shell passes one that
 * makes a system call (user/print.c).
 *
 * Supported (PRN-1, PRN-2):
 *   %s string   %c character   %d signed   %u unsigned   %x hex   %p pointer   %%
 *   'l' for 64-bit values: %ld %lu %lx
 *   width and flags: %8d (pad to 8), %08x (pad with zeros), %-16s (pad on the right)
 */
#ifndef LIB_PRINTF_H
#define LIB_PRINTF_H

#include <stdarg.h>

/* A function that outputs one character somewhere. "context" is passed through untouched. */
typedef void (*output_char_fn)(char c, void *context);

/* Format "format" with the arguments in "args", sending each character to "output". */
void format_output(output_char_fn output, void *context, const char *format, va_list args);

#endif /* LIB_PRINTF_H */
