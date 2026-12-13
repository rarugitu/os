/*
 * string.c — simple byte-at-a-time memory and string functions
 *
 * Real C libraries use clever word-at-a-time tricks to make these fast.
 * Grazie keeps the obvious loops: they are easy to check, and our strings
 * are tiny. Byte-at-a-time also never makes an unaligned access, which
 * matters while the MMU is off (PRD 0001, technical notes).
 *
 * This file is compiled twice: once into the kernel and once into the
 * shell.
 *
 * Read next: kernel/main.c.
 */
#include "lib/string.h"

void *memset(void *destination, int value, size_t count)
{
    unsigned char *d = destination;
    while (count--) {
        *d++ = (unsigned char)value;
    }
    return destination;
}

void *memcpy(void *destination, const void *source, size_t count)
{
    unsigned char *d = destination;
    const unsigned char *s = source;
    while (count--) {
        *d++ = *s++;
    }
    return destination;
}

/* Compare byte by byte; the result's sign says which block is "bigger". */
int memcmp(const void *a, const void *b, size_t count)
{
    const unsigned char *x = a;
    const unsigned char *y = b;
    for (size_t i = 0; i < count; i++) {
        if (x[i] != y[i]) {
            return x[i] - y[i];
        }
    }
    return 0;
}

size_t strlen(const char *s)
{
    size_t length = 0;
    while (s[length] != '\0') {
        length++;
    }
    return length;
}

/* Returns 0 if the strings are equal, otherwise the difference of the first mismatch. */
int strcmp(const char *a, const char *b)
{
    while (*a != '\0' && *a == *b) {
        a++;
        b++;
    }
    return (unsigned char)*a - (unsigned char)*b;
}
