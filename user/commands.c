/*
 * commands.c — the shell's built-in commands
 *
 * Each command is an ordinary C function that receives its words the same
 * way a C program's main() does: argc is how many there are, argv[0] is the
 * command name, argv[1] the first argument, and so on. It returns 0 on
 * success, or 1 after printing an error.
 *
 * ---------------------------------------------------------------------------
 * Exercise: add your own command
 * ---------------------------------------------------------------------------
 * Let's add `hello NAME`, which prints "Hello, NAME!".
 *
 *  1. Write the function, next to the others below:
 *
 *        static int command_hello(int argc, char **argv)
 *        {
 *            if (argc != 2) {
 *                return print_usage(find_command("hello"));
 *            }
 *            printf("Hello, %s!\n", argv[1]);
 *            return 0;
 *        }
 *
 *  2. Add a row to the commands[] table at the bottom of this file:
 *
 *        {"hello", "hello NAME", "say hello", command_hello},
 *
 *  3. Add a test to tests/shell.txt, so CI checks it from now on:
 *
 *        > hello Heniek
 *        < ^Hello, Heniek!$
 *
 *  4. Run `make test`, then `make run` and type `hello` yourself.
 * ---------------------------------------------------------------------------
 *
 * Read next: kernel/syscall.c, the kernel side of the system calls used here.
 */
#include <stdint.h>

#include "user/shell.h"
#include "user/syscalls.h"
#include "lib/string.h"

#define PEEK_DEFAULT_BYTES 64
#define PEEK_MAX_BYTES     4096
#define PEEK_BYTES_PER_ROW 16

#define NANOSECONDS_PER_SECOND      1000000000UL
#define NANOSECONDS_PER_MILLISECOND 1000000UL

/* MIDR_EL1 (Main ID Register) fields: who designed the CPU, and which model it is. */
#define MIDR_IMPLEMENTER_SHIFT 24
#define MIDR_PART_SHIFT        4
#define MIDR_PART_MASK         0xfff
#define IMPLEMENTER_ARM        0x41 /* 'A' for Arm Ltd. */
#define PART_CORTEX_A53        0xd03
#define PART_CORTEX_A72        0xd08
#define PART_CORTEX_A76        0xd0b

/* ---------------------------------------------------------------------- */

static int command_help(int argc, char **argv)
{
    (void)argc;
    (void)argv;
    for (int i = 0; i < command_count; i++) {
        printf("%-16s %s\n", commands[i].usage, commands[i].help); /* SH-20 */
    }
    return 0;
}

static int command_echo(int argc, char **argv)
{
    for (int i = 1; i < argc; i++) {
        printf(i > 1 ? " %s" : "%s", argv[i]); /* single spaces between words (SH-21) */
    }
    printf("\n");
    return 0;
}

static int command_uptime(int argc, char **argv)
{
    (void)argc;
    (void)argv;
    uint64_t ns = sys_uptime();
    printf("%lu.%03lu s\n", ns / NANOSECONDS_PER_SECOND,
           (ns % NANOSECONDS_PER_SECOND) / NANOSECONDS_PER_MILLISECOND); /* SH-22 */
    return 0;
}

/* Turn the part number from MIDR_EL1 into a CPU name we recognize. */
static const char *cpu_name(uint64_t midr)
{
    if (((midr >> MIDR_IMPLEMENTER_SHIFT) & 0xff) != IMPLEMENTER_ARM) {
        return "unknown CPU";
    }
    switch ((midr >> MIDR_PART_SHIFT) & MIDR_PART_MASK) {
    case PART_CORTEX_A53: return "Arm Cortex-A53";
    case PART_CORTEX_A72: return "Arm Cortex-A72";
    case PART_CORTEX_A76: return "Arm Cortex-A76";
    default: return "an Arm CPU";
    }
}

static int command_info(int argc, char **argv)
{
    (void)argc;
    (void)argv;
    struct system_info info;
    if (sys_info(&info) != 0) {
        printf("info: the kernel refused\n");
        return 1;
    }
    printf("CPU          : %s (MIDR_EL1 %lx)\n", cpu_name(info.midr), info.midr);
    printf("Timer        : %lu Hz\n", info.timer_hz);
    printf("Kernel       : EL%u, at %p, %lu KiB of memory\n", info.kernel_el,
           (void *)info.kernel_base, info.kernel_size / 1024);
    if (info.user_size != 0) {
        printf("This shell   : EL%u, user memory at %p, %lu KiB\n", info.caller_el,
               (void *)info.user_base, info.user_size / 1024);
    } else {
        printf("This shell   : EL%u, inside the kernel\n", info.caller_el);
    }
    if (info.screen_width != 0) {
        printf("Screen       : %ux%u, 32 bpp, %ux%u characters\n", info.screen_width,
               info.screen_height, info.screen_columns, info.screen_rows);
    } else {
        printf("Screen       : none\n");
    }
    if (info.sleeps) { /* PRD 0011 IDLE-4 */
        printf("Idle         : %u.%u%% of the time since boot\n", info.idle_permille / 10,
               info.idle_permille % 10);
    } else {
        printf("Idle         : never: no interrupt controller, so the CPU polls\n");
    }
    return 0;
}

/* Print one row of a hexdump: the address, four 32-bit words, then the bytes as text. */
static void peek_row(uintptr_t address, unsigned int bytes)
{
    const volatile uint32_t *words = (const volatile uint32_t *)address;
    uint32_t row[PEEK_BYTES_PER_ROW / 4];

    printf("%08lx:", (unsigned long)address);
    for (unsigned int i = 0; i < PEEK_BYTES_PER_ROW / 4; i++) {
        if (i * 4 < bytes) {
            row[i] = words[i]; /* read memory one aligned 32-bit word at a time */
            printf(" %08x", row[i]);
        } else {
            printf("         ");
        }
    }
    printf("  ");
    /* The same bytes as characters; '.' for anything unprintable. ARM is
     * little-endian: the lowest byte of each word comes first in memory. */
    for (unsigned int i = 0; i < bytes; i++) {
        char c = (char)(row[i / 4] >> (8 * (i % 4)));
        printf("%c", (c >= ' ' && c <= '~') ? c : '.');
    }
    printf("\n");
}

static int command_peek(int argc, char **argv)
{
    uint64_t address;
    uint64_t count = PEEK_DEFAULT_BYTES;

    if (argc < 2 || argc > 3) {
        return print_usage(find_command("peek"));
    }
    if (!parse_number(argv[1], &address) || (argc == 3 && !parse_number(argv[2], &count))) {
        printf("peek: not a number (use decimal like 64 or hex like 0x40)\n");
        return 1;
    }
    if (address % 4 != 0) {
        /* We read whole 32-bit words, which must be 4-byte aligned on device
         * memory (and in M1/M2, when the MMU was off, on all memory). */
        printf("peek: ADDR must be a multiple of 4\n");
        return 1;
    }
    if (count == 0 || count > PEEK_MAX_BYTES) {
        printf("peek: N must be between 1 and %d\n", PEEK_MAX_BYTES);
        return 1;
    }
    for (uint64_t offset = 0; offset < count; offset += PEEK_BYTES_PER_ROW) {
        uint64_t left = count - offset;
        peek_row((uintptr_t)(address + offset),
                 left < PEEK_BYTES_PER_ROW ? (unsigned int)left : PEEK_BYTES_PER_ROW);
    }
    return 0;
}

/*
 * fault KIND: deliberately break the rules, to watch the kernel/user
 * isolation work (PRD 0005 SHU-4). Every kind makes the CPU raise an
 * exception. The kernel reports it, restarts the shell, and keeps running.
 * If any of the "isolation is broken" lines ever prints, something is wrong.
 */
static int command_fault(int argc, char **argv)
{
    struct system_info info;
    if (argc != 2 || sys_info(&info) != 0) {
        return print_usage(find_command("fault"));
    }
    volatile uint32_t *kernel = (volatile uint32_t *)info.kernel_base;
    const char *kind = argv[1];

    if (strcmp(kind, "kread") == 0) {
        printf("Reading kernel memory at %p...\n", (void *)kernel);
        printf("read %x: isolation is broken!\n", *kernel);
    } else if (strcmp(kind, "kwrite") == 0) {
        printf("Writing kernel memory at %p...\n", (void *)kernel);
        *kernel = 0;
        printf("wrote it: isolation is broken!\n");
    } else if (strcmp(kind, "kexec") == 0) {
        printf("Jumping into kernel code at %p...\n", (void *)kernel);
        ((void (*)(void))info.kernel_base)();
        printf("it ran: isolation is broken!\n");
    } else if (strcmp(kind, "priv") == 0) {
        printf("Reading SCTLR_EL1, a kernel-only register...\n");
        __asm__ volatile("mrs x0, sctlr_el1" ::: "x0");
        printf("it worked: isolation is broken!\n");
    } else if (strcmp(kind, "dev") == 0) {
        printf("Reading the UART's registers at %p directly...\n", (void *)info.uart_base);
        printf("read %x: isolation is broken!\n", *(volatile uint32_t *)info.uart_base);
    } else {
        return print_usage(find_command("fault"));
    }
    return 1;
}

/*
 * mouse: show where the pointer is and which buttons are held, every time
 * that changes, until a key is pressed (PRD 0010 HID-5). The kernel reads the
 * USB mouse or tablet; we only ask it, over and over.
 */
#define BUTTON_LEFT   1
#define BUTTON_RIGHT  2
#define BUTTON_MIDDLE 4

static int command_mouse(int argc, char **argv)
{
    (void)argc;
    (void)argv;
    struct mouse_state now, shown = {-1, -1, 0, 0, 0};
    if (sys_mouse(&now) != 0 || !now.present) {
        printf("no mouse\n");
        return 1;
    }
    printf("Move the mouse; press any key to stop.\n");
    while (!now.key_waiting) {
        if (now.x != shown.x || now.y != shown.y || now.buttons != shown.buttons) {
            printf("x=%d y=%d buttons=%c%c%c\n", (int)now.x, (int)now.y,
                   now.buttons & BUTTON_LEFT ? 'L' : '-', now.buttons & BUTTON_MIDDLE ? 'M' : '-',
                   now.buttons & BUTTON_RIGHT ? 'R' : '-');
            shown = now;
        }
        sys_mouse(&now);
    }
    char key;
    sys_read(&key, 1); /* the key that stopped us: don't leave it for the shell */
    return 0;
}

/*
 * spin: loop forever, doing nothing, to show that Ctrl+C stops a program
 * stuck in a loop (PRD 0011 BRK-3). The kernel's 10 ms tick interrupts it,
 * sees the Ctrl+C, and starts the shell again (kernel/idle.c).
 */
static int command_spin(int argc, char **argv)
{
    (void)argc;
    (void)argv;
    printf("Spinning forever; press Ctrl+C to stop.\n");
    for (;;) {
        /* nothing: C promises a loop like this one really runs forever */
    }
    return 0; /* never reached, but GCC asks for it */
}

#ifdef TEST_SYSCALLS
/*
 * sctest: call the kernel with bad arguments on purpose and print what it
 * answers. Built only for tests (make TEST_SYSCALLS=1); tests/syscalls.txt
 * checks the results (PRD 0003 TST-9).
 */
#define BAD_HUGE_ADDRESS 0xfffffffffffffff0UL /* near the top of 64-bit space */

static void sctest_line(const char *what, long result)
{
    printf("sctest: %s = %ld\n", what, result);
}

static int command_sctest(int argc, char **argv)
{
    (void)argc;
    (void)argv;
    struct system_info info;
    sys_info(&info);
    uint64_t user_end = info.user_base + info.user_size;

    sctest_line("write(valid)", sys_call(SYSCALL_WRITE, (uint64_t)"ok\n", 3));
    sctest_line("write(kernel address)", sys_call(SYSCALL_WRITE, info.kernel_base, 16));
    sctest_line("write(past end of user memory)", sys_call(SYSCALL_WRITE, user_end - 8, 16));
    sctest_line("write(wrapping length)", sys_call(SYSCALL_WRITE, BAD_HUGE_ADDRESS, 32));
    sctest_line("read(kernel address)", sys_call(SYSCALL_READ, info.kernel_base, 1));
    sctest_line("sysinfo(kernel address)", sys_call(SYSCALL_SYSINFO, info.kernel_base, 0));
    sctest_line("sysinfo(device address)", sys_call(SYSCALL_SYSINFO, info.uart_base, 0));
    sctest_line("power(7)", sys_call(SYSCALL_POWER, 7, 0));
    sctest_line("syscall 99", sys_call(99, 0, 0));
    return 0;
}
#endif

static int command_reboot(int argc, char **argv)
{
    (void)argc;
    (void)argv;
    sys_power(POWER_REBOOT);
    printf("reboot: failed\n"); /* only reached if the kernel couldn't do it */
    return 1;
}

static int command_poweroff(int argc, char **argv)
{
    (void)argc;
    (void)argv;
    sys_power(POWER_OFF);
    printf("poweroff: failed\n");
    return 1;
}

/* The command table: `help` lists commands in this order. */
const struct command commands[] = {
    {"help", "help", "list commands", command_help},
    {"echo", "echo ARGS...", "print the arguments", command_echo},
    {"uptime", "uptime", "seconds since boot", command_uptime},
    {"info", "info", "CPU and system information", command_info},
    {"peek", "peek ADDR [N]", "hexdump N bytes (default 64) at ADDR", command_peek},
    {"fault", "fault KIND", "break a rule: kread kwrite kexec priv dev", command_fault},
    {"mouse", "mouse", "show the mouse pointer and buttons, until a key", command_mouse},
    {"spin", "spin", "loop forever, until Ctrl+C", command_spin},
#ifdef TEST_SYSCALLS
    {"sctest", "sctest", "test the kernel's system-call checks", command_sctest},
#endif
    {"reboot", "reboot", "restart the machine", command_reboot},
    {"poweroff", "poweroff", "switch the machine off", command_poweroff},
};
const int command_count = sizeof(commands) / sizeof(commands[0]);
