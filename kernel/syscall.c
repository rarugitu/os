/*
 * syscall.c — carrying out system calls for the user program
 *
 * A system call arrives as a trap frame (cpu/usermode.S): the program put
 * the call number in x8 and up to six arguments in x0..x5, then executed
 * `svc #0`. syscall_dispatch() looks at x8, does the work, and writes the
 * result into the frame's x0, which is where the program will find it
 * once we return to it. The numbers and structures are defined in
 * kernel/syscall_abi.h, the contract both sides include.
 *
 * Every argument is untrusted. Numbers may be nonsense, and pointers may
 * point at kernel memory. That's why all user memory is accessed only
 * through kernel/uaccess.c, and why bad arguments produce an error code
 * instead of a crash (SYS-7, CHK-1..3).
 *
 * Read next: kernel/uaccess.c.
 */
#include <stdint.h>

#include "kernel/kernel.h"
#include "kernel/syscall_abi.h"
#include "kernel/user.h"
#include "board/board.h"
#include "cpu/cpu.h"
#include "cpu/exceptions.h"
#include "cpu/mmu.h"
#include "drivers/hid.h"
#include "drivers/screen.h"
#include "lib/string.h"

/* Linker-script symbols: their *addresses* are what we want (see linker.ld). */
extern char __kernel_start[], __kernel_end[], __user_base[];

#define NANOSECONDS_PER_SECOND 1000000000UL

/* Data moves between user and kernel memory through a small buffer on the
 * kernel stack, in chunks of this size. */
#define CHUNK_SIZE 256

/* write(buffer, length): print bytes from user memory (SYS-2). */
static long syscall_write(uint64_t user_buffer, uint64_t length)
{
    char chunk[CHUNK_SIZE];

    if (!user_range_ok(user_buffer, length)) {
        return ERROR_FAULT; /* check everything before printing anything */
    }
    for (uint64_t done = 0; done < length; done += CHUNK_SIZE) {
        uint64_t n = length - done < CHUNK_SIZE ? length - done : CHUNK_SIZE;
        /* Copy first, then use: the kernel works on its own copy. */
        copy_from_user(chunk, user_buffer + done, n);
        for (uint64_t i = 0; i < n; i++) {
            console_putc(chunk[i]); /* serial port and screen */
        }
    }
    return (long)length;
}

/* read(buffer, length): wait for the first byte, then take what's already there (SYS-3). */
static long syscall_read(uint64_t user_buffer, uint64_t length)
{
    char chunk[CHUNK_SIZE];
    uint64_t count = 0;

    if (!user_range_ok(user_buffer, length)) {
        return ERROR_FAULT; /* fail before waiting for input */
    }
    if (length == 0) {
        return 0;
    }
    chunk[count++] = (char)console_getc(); /* serial port or USB keyboard */
    while (count < length && count < CHUNK_SIZE) {
        int c = console_try_getc();
        if (c < 0) {
            break; /* nothing more waiting */
        }
        chunk[count++] = (char)c;
    }
    copy_to_user(user_buffer, chunk, count);
    return (long)count;
}

/*
 * uptime(): nanoseconds since boot (SYS-4). The counter ticks at CNTFRQ_EL0
 * ticks per second. To avoid overflowing 64 bits, convert whole seconds and
 * the remainder separately: ticks * 1e9 overflows after a few minutes.
 */
static long syscall_uptime(void)
{
    uint64_t ticks = read_sysreg(cntpct_el0) - kernel_boot_ticks;
    uint64_t frequency = read_sysreg(cntfrq_el0);
    uint64_t seconds = ticks / frequency;
    uint64_t remainder = ticks % frequency;
    return (long)(seconds * NANOSECONDS_PER_SECOND +
                  remainder * NANOSECONDS_PER_SECOND / frequency);
}

/* sysinfo(info): fill in a struct system_info in user memory (SYS-5). */
static long syscall_sysinfo(const struct trap_frame *frame, uint64_t user_info)
{
    struct system_info info = {
        .midr = read_sysreg(midr_el1),
        .timer_hz = read_sysreg(cntfrq_el0),
        .kernel_base = (uint64_t)__kernel_start,
        .kernel_size = (uint64_t)(__kernel_end - __kernel_start),
        .user_base = (uint64_t)__user_base,
        .user_size = USER_MEMORY_SIZE,
        .uart_base = BOARD_UART_BASE,
        /* EL0 can't read CurrentEL, but the kernel knows where the call
         * came from: it's in the saved program state (SPSR). */
        .caller_el = frame_exception_level(frame),
        .kernel_el = current_el(),
    };
    struct screen_size screen = screen_size(); /* all 0 without a screen */
    info.screen_width = screen.width;
    info.screen_height = screen.height;
    info.screen_columns = screen.columns;
    info.screen_rows = screen.rows;
    info.sleeps = (uint32_t)idle_can_sleep();
    info.idle_permille = idle_permille();
    return copy_to_user(user_info, &info, sizeof(info));
}

/* power(operation): switch off or restart the machine (SYS-6). */
static long syscall_power(uint64_t operation)
{
    if (operation == POWER_OFF) {
        board_power_off();
    }
    if (operation == POWER_REBOOT) {
        board_reset();
    }
    return ERROR_INVALID;
}

/* mouse(state): where the pointer is, and whether a key is waiting (PRD 0010
 * HID-5). It returns when something changed since the last call, or after
 * 100 ms: so the `mouse` command, which asks over and over, mostly sleeps
 * (PRD 0011 IDLE-3). */
#define MOUSE_WAIT_DIVISOR 10 /* a tenth of a second */

static void read_mouse(struct mouse_state *state)
{
    struct hid_pointer pointer;
    state->key_waiting = (uint32_t)console_key_waiting(); /* also polls USB: news first */
    hid_pointer(&pointer);
    state->x = pointer.x;
    state->y = pointer.y;
    state->buttons = pointer.buttons;
    state->present = (uint32_t)pointer.present;
}

static long syscall_mouse(uint64_t user_state)
{
    static struct mouse_state last; /* what the previous call returned */
    struct mouse_state state;
    uint64_t give_up = read_sysreg(cntpct_el0) + read_sysreg(cntfrq_el0) / MOUSE_WAIT_DIVISOR;

    read_mouse(&state);
    while (memcmp(&state, &last, sizeof(state)) == 0 && read_sysreg(cntpct_el0) < give_up) {
        cpu_idle();
        read_mouse(&state);
    }
    last = state;
    return copy_to_user(user_state, &state, sizeof(state));
}

void syscall_dispatch(struct trap_frame *frame)
{
    uint64_t number = frame->x[8];
    uint64_t arg0 = frame->x[0];
    uint64_t arg1 = frame->x[1];
    long result;

    switch (number) {
    case SYSCALL_EXIT:
        user_program_exited((int)arg0); /* never returns */
    case SYSCALL_WRITE:
        result = syscall_write(arg0, arg1);
        break;
    case SYSCALL_READ:
        result = syscall_read(arg0, arg1);
        break;
    case SYSCALL_UPTIME:
        result = syscall_uptime();
        break;
    case SYSCALL_SYSINFO:
        result = syscall_sysinfo(frame, arg0);
        break;
    case SYSCALL_POWER:
        result = syscall_power(arg0);
        break;
    case SYSCALL_MOUSE:
        result = syscall_mouse(arg0);
        break;
    default:
        result = ERROR_NOSYS; /* no such system call: the program keeps running (SYS-7) */
        break;
    }
    frame->x[0] = (uint64_t)result; /* the program finds the result in x0 */
}
