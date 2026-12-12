/*
 * shell.c — Grazie's interactive shell: read a line, split it, run it
 *
 * The shell is the only program Grazie runs. Its whole life is one loop:
 *
 *     print "> "  ->  read a line  ->  split it into words  ->  run the command
 *
 * Reading a line is more work than it sounds, because nobody else does it
 * for us: there's no terminal driver. Every key arrives as a raw byte, and
 * the shell itself must echo it back so you can see what you type, erase
 * characters on Backspace, and ignore keys it doesn't understand. That's
 * the "line editor" (PRD 0002, SH-1 .. SH-7).
 *
 * The shell only talks to the kernel through user/syscalls.h. In M2 it's
 * linked into the kernel; in M3 the very same file becomes a separate,
 * unprivileged user program.
 *
 * Read next: user/commands.c, the commands themselves.
 */
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "user/shell.h"
#include "user/syscalls.h"
#include "lib/string.h"

#define LINE_SIZE     128 /* bytes in the line buffer, including the final '\0' (SH-4) */
#define MAX_ARGUMENTS 8   /* words per command line (SH-10) */

/* Special keys, as the raw bytes a terminal sends. */
#define KEY_CTRL_C    0x03 /* "interrupt": discard the line (SH-5) */
#define KEY_BACKSPACE 0x08
#define KEY_LINE_FEED '\n'
#define KEY_RETURN    '\r'
#define KEY_CTRL_U    0x15 /* "kill line": clear what's been typed (SH-6) */
#define KEY_ESCAPE    0x1b /* starts escape sequences such as the arrow keys */
#define KEY_DELETE    0x7f /* what most terminals send for Backspace */

/* ---------------------------------------------------------------------- */
/* Small output helpers                                                   */
/* ---------------------------------------------------------------------- */

static void put_char(char c)
{
    sys_write(&c, 1);
}

static void put_string(const char *s)
{
    sys_write(s, strlen(s));
}

/* Erase the character left of the cursor: step back, overwrite with a space, step back. */
static void erase_one_char(void)
{
    put_string("\b \b");
}

/* ---------------------------------------------------------------------- */
/* The line editor                                                        */
/* ---------------------------------------------------------------------- */

static char read_key(void)
{
    char c;
    sys_read(&c, 1);
    return c;
}

/*
 * Arrow keys and other special keys arrive as "escape sequences": ESC, '[',
 * then a few bytes ending in a letter (for example ESC [ A is "up arrow").
 * We don't support them, so we read and drop the whole sequence (SH-7).
 */
static void skip_escape_sequence(void)
{
    if (read_key() != '[') {
        return; /* a lone ESC (or ESC + one key): already consumed */
    }
    char c;
    do {
        c = read_key();
    } while (!(c >= 0x40 && c <= 0x7e)); /* the final byte is in '@'..'~' */
}

/*
 * Read one line into "line" (at most LINE_SIZE - 1 characters), echoing as
 * we go. Returns false if the line was cancelled with Ctrl-C.
 */
static bool read_line(char *line)
{
    /* A terminal may end a line with "\r\n". The '\r' already finished the
     * line, so we remember it and ignore a '\n' that comes right after (SH-2). */
    static bool last_was_return = false;
    size_t length = 0;

    for (;;) {
        char c = read_key();
        bool previous_was_return = last_was_return;
        last_was_return = (c == KEY_RETURN);

        if (c == KEY_RETURN || c == KEY_LINE_FEED) {
            if (c == KEY_LINE_FEED && previous_was_return) {
                continue; /* the second half of "\r\n" */
            }
            put_char('\n');
            line[length] = '\0';
            return true;
        } else if (c == KEY_BACKSPACE || c == KEY_DELETE) {
            if (length > 0) { /* nothing to erase on an empty line (SH-3) */
                length--;
                erase_one_char();
            }
        } else if (c == KEY_CTRL_C) {
            put_string("^C\n");
            return false;
        } else if (c == KEY_CTRL_U) {
            while (length > 0) {
                length--;
                erase_one_char();
            }
        } else if (c == KEY_ESCAPE) {
            skip_escape_sequence();
        } else if (c >= ' ' && c <= '~') { /* a printable character */
            if (length < LINE_SIZE - 1) {
                line[length++] = c;
                put_char(c); /* echo it, so you can see what you typed */
            } else {
                put_char('\a'); /* line full: ring the terminal bell (SH-4) */
            }
        }
        /* Any other control character is ignored (SH-7). */
    }
}

/* ---------------------------------------------------------------------- */
/* Parsing                                                                */
/* ---------------------------------------------------------------------- */

/*
 * Split "line" into words separated by spaces or tabs. We don't copy the
 * words: we write a '\0' after each one inside "line" itself and point
 * argv[] at their starts. Returns the number of words, or -1 if too many.
 */
static int split_into_words(char *line, char **argv)
{
    int argc = 0;
    char *p = line;

    for (;;) {
        while (*p == ' ' || *p == '\t') {
            p++; /* skip the gap before the next word */
        }
        if (*p == '\0') {
            return argc;
        }
        if (argc == MAX_ARGUMENTS) {
            return -1;
        }
        argv[argc++] = p;
        while (*p != '\0' && *p != ' ' && *p != '\t') {
            p++; /* walk to the end of this word */
        }
        if (*p != '\0') {
            *p++ = '\0'; /* end the word here and continue after it */
        }
    }
}

/* Value of one hex digit, or -1 if the character isn't one. */
static int hex_digit_value(char c)
{
    if (c >= '0' && c <= '9') {
        return c - '0';
    }
    if (c >= 'a' && c <= 'f') {
        return c - 'a' + 10;
    }
    if (c >= 'A' && c <= 'F') {
        return c - 'A' + 10;
    }
    return -1;
}

bool parse_number(const char *text, uint64_t *value)
{
    unsigned int base = 10;
    uint64_t result = 0;

    if (text[0] == '0' && (text[1] == 'x' || text[1] == 'X')) {
        base = 16;
        text += 2;
    }
    if (*text == '\0') {
        return false; /* "" or just "0x" */
    }
    for (; *text != '\0'; text++) {
        int digit = hex_digit_value(*text);
        if (digit < 0 || (unsigned int)digit >= base) {
            return false; /* not a digit in this base */
        }
        if (result > (UINT64_MAX - (uint64_t)digit) / base) {
            return false; /* too big for 64 bits */
        }
        result = result * base + (uint64_t)digit;
    }
    *value = result;
    return true;
}

/* ---------------------------------------------------------------------- */
/* Running commands                                                       */
/* ---------------------------------------------------------------------- */

const struct command *find_command(const char *name)
{
    for (int i = 0; i < command_count; i++) {
        if (strcmp(commands[i].name, name) == 0) {
            return &commands[i];
        }
    }
    return NULL;
}

int print_usage(const struct command *command)
{
    printf("usage: %s\n", command->usage);
    return 1;
}

static void run_line(char *line)
{
    char *argv[MAX_ARGUMENTS];
    int argc = split_into_words(line, argv);

    if (argc < 0) {
        printf("too many arguments (at most %d words)\n", MAX_ARGUMENTS);
        return;
    }
    if (argc == 0) {
        return; /* an empty line: just show the prompt again (SH-12) */
    }
    const struct command *command = find_command(argv[0]);
    if (command == NULL) {
        printf("unknown command: %s\n", argv[0]); /* SH-13 */
        return;
    }
    command->run(argc, argv);
}

void shell_main(void)
{
    char line[LINE_SIZE];

    put_string("Type 'help' for commands.\n");
    for (;;) {
        put_string("> "); /* the prompt (SH-1) */
        if (read_line(line)) {
            run_line(line);
        }
    }
}
