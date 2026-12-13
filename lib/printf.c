/*
 * printf.c — a tiny printf engine (see lib/printf.h for what it supports)
 *
 * How it works: walk the format string one character at a time. Ordinary
 * characters are output as they are. A '%' starts a "conversion
 * specification": optional flags ('-', '0'), an optional width, an optional
 * 'l' (long, 64-bit), and finally a letter saying what kind of value comes
 * next in the argument list.
 *
 * The values themselves arrive through C's variable-argument mechanism
 * (stdarg.h): va_arg(args, type) takes the next argument, and *we* must
 * know its type, which is exactly what the conversion letter tells us.
 *
 * This file is compiled twice: once into the kernel and once into the
 * shell (PRD 0005 USR-2). It must not call anything except its "output"
 * function.
 *
 * Read next: lib/string.c.
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "lib/printf.h"

/* Everything we've parsed about one %-conversion. */
struct conversion {
    bool left_align; /* '-' flag: pad on the right instead of the left */
    bool zero_pad;   /* '0' flag: pad numbers with zeros instead of spaces */
    int width;       /* minimum number of characters to output */
};

/* Output "text" (length "length"), padded to the requested width. */
static void output_padded(output_char_fn output, void *context, const char *text, int length,
                          const struct conversion *conv)
{
    int padding = conv->width > length ? conv->width - length : 0;
    char pad_char = (conv->zero_pad && !conv->left_align) ? '0' : ' ';

    if (!conv->left_align) {
        for (int i = 0; i < padding; i++) {
            output(pad_char, context);
        }
    }
    for (int i = 0; i < length; i++) {
        output(text[i], context);
    }
    if (conv->left_align) {
        for (int i = 0; i < padding; i++) {
            output(' ', context);
        }
    }
}

/*
 * Output an unsigned number in base 10 or 16. Digits come out of the
 * "% base" arithmetic backwards (lowest digit first), so we fill a small
 * buffer from its end towards its start. 2^64 has at most 20 decimal
 * digits; one more for a '-' sign (PRN-3: no buffer over 32 bytes).
 */
static void output_number(output_char_fn output, void *context, uint64_t value, unsigned int base,
                          bool negative, const struct conversion *conv)
{
    static const char digits[] = "0123456789abcdef";
    char buffer[24];
    int position = sizeof(buffer);

    do {
        buffer[--position] = digits[value % base];
        value /= base;
    } while (value != 0);

    if (negative) {
        /* With zero padding the sign must come before the zeros: "-0042". */
        if (conv->zero_pad && conv->width > 0) {
            output('-', context);
            struct conversion rest = *conv;
            rest.width--;
            output_padded(output, context, &buffer[position], (int)sizeof(buffer) - position,
                          &rest);
            return;
        }
        buffer[--position] = '-';
    }
    output_padded(output, context, &buffer[position], (int)sizeof(buffer) - position, conv);
}

void format_output(output_char_fn output, void *context, const char *format, va_list args)
{
    for (const char *p = format; *p != '\0'; p++) {
        if (*p != '%') {
            output(*p, context); /* an ordinary character */
            continue;
        }

        /* Parse the flags, the width and the length modifier. */
        struct conversion conv = {false, false, 0};
        p++;
        for (;; p++) {
            if (*p == '-') {
                conv.left_align = true;
            } else if (*p == '0') {
                conv.zero_pad = true;
            } else {
                break;
            }
        }
        while (*p >= '0' && *p <= '9') {
            conv.width = conv.width * 10 + (*p - '0');
            p++;
        }
        bool is_long = false;
        while (*p == 'l') { /* accept both 'l' and 'll': both mean 64 bits here */
            is_long = true;
            p++;
        }

        /* Finally the conversion letter: which type of argument comes next. */
        switch (*p) {
        case 'd': {
            int64_t value = is_long ? va_arg(args, long) : va_arg(args, int);
            /* Negate as unsigned, so even the most negative number works. */
            uint64_t magnitude = value < 0 ? -(uint64_t)value : (uint64_t)value;
            output_number(output, context, magnitude, 10, value < 0, &conv);
            break;
        }
        case 'u':
        case 'x': {
            uint64_t value = is_long ? va_arg(args, unsigned long) : va_arg(args, unsigned int);
            output_number(output, context, value, *p == 'x' ? 16 : 10, false, &conv);
            break;
        }
        case 'p': {
            /* Pointers: always "0x" plus 16 hex digits, so addresses line up. */
            uintptr_t value = (uintptr_t)va_arg(args, void *);
            struct conversion pointer_conv = {false, true, 16};
            output('0', context);
            output('x', context);
            output_number(output, context, value, 16, false, &pointer_conv);
            break;
        }
        case 's': {
            const char *text = va_arg(args, const char *);
            if (text == NULL) {
                text = "(null)";
            }
            int length = 0;
            while (text[length] != '\0') {
                length++;
            }
            output_padded(output, context, text, length, &conv);
            break;
        }
        case 'c': {
            char c = (char)va_arg(args, int); /* chars are passed as int in "..." */
            output_padded(output, context, &c, 1, &conv);
            break;
        }
        case '%':
            output('%', context);
            break;
        case '\0':
            return; /* the format ended right after '%': stop */
        default:
            /* Unknown conversion: print it as-is so the mistake is visible. */
            output('%', context);
            output(*p, context);
            break;
        }
    }
}
