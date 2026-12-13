/*
 * string.h — the handful of memory and string functions Heniek needs
 *
 * These have the same names and behaviour as the standard C ones. That
 * matters: compilers sometimes insert calls to memset/memcpy/memcmp by
 * themselves (for example to copy a struct), so they must exist under
 * exactly these names (PRN-4). Implementations are in lib/string.c.
 */
#ifndef LIB_STRING_H
#define LIB_STRING_H

#include <stddef.h>

void *memset(void *destination, int value, size_t count);
void *memcpy(void *destination, const void *source, size_t count);
int memcmp(const void *a, const void *b, size_t count);
size_t strlen(const char *s);
int strcmp(const char *a, const char *b);

#endif /* LIB_STRING_H */
