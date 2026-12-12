/*
 * shell.h — what the shell's files share with each other
 *
 * The shell is split in two: user/shell.c reads and parses what you type,
 * user/commands.c contains the commands themselves. This header connects
 * them, and declares printf() from user/print.c.
 */
#ifndef USER_SHELL_H
#define USER_SHELL_H

#include <stdbool.h>
#include <stdint.h>

/* One built-in command: its name, how to use it, what it does, and the code. */
struct command {
    const char *name;                    /* what you type, e.g. "peek" */
    const char *usage;                   /* e.g. "peek ADDR [N]" */
    const char *help;                    /* one-line description for `help` */
    int (*run)(int argc, char **argv);   /* the function; argv[0] is the name */
};

/* The table of commands, defined in user/commands.c. */
extern const struct command commands[];
extern const int command_count;

/* The shell's main loop: read a line, run it, repeat. */
void shell_main(void);

/* Parse "123" or "0x7b" into *value. Returns false if it isn't a valid number (SH-15). */
bool parse_number(const char *text, uint64_t *value);

/* Print "usage: ..." for a command used with the wrong arguments (SH-14). Returns 1. */
int print_usage(const struct command *command);

/* Find a command by name, or NULL if there is none. */
const struct command *find_command(const char *name);

/* printf() for the shell; output goes through sys_write() (user/print.c). */
void printf(const char *format, ...) __attribute__((format(printf, 1, 2)));

#endif /* USER_SHELL_H */
