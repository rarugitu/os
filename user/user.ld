/*
 * user.ld — memory layout of the shell program
 *
 * The shell is linked on its own, as a separate program, to run at
 * USER_BASE: the start of the 2 MiB user memory block (the Makefile
 * passes the address for the board with --defsym). The kernel copies the
 * resulting bytes to exactly that address before starting it
 * (kernel/user_loader.c).
 *
 *   USER_BASE  .text    code; _user_start from user/start.S comes first
 *              .rodata  constants and strings
 *              .data    initialized variables
 *              .bss     zeroed variables (the kernel zeroes the whole block)
 *   ...free space...
 *   USER_BASE + 2 MiB   top of the stack, growing down
 *
 * Because this is a separate link, the shell can't call kernel functions:
 * any attempt is an "undefined reference" error (PRD 0005 USR-1, 0003 BLD-5).
 */

ENTRY(_user_start)

SECTIONS
{
    . = USER_BASE;

    .text : {
        KEEP(*(.text.start))   /* _user_start must be first: the kernel jumps here */
        *(.text .text.*)
    }
    .rodata : {
        *(.rodata .rodata.*)
    }
    .data : {
        *(.data .data.*)
    }
    .bss (NOLOAD) : {
        *(.bss .bss.* COMMON)
    }

    /* The program (code, data and .bss) must fit in the lower half of the
     * 2 MiB block; the upper half is left for its stack. */
    ASSERT(. <= USER_BASE + 0x100000, "the shell is too big for user memory")

    /DISCARD/ : {
        *(.comment) *(.note*) *(.eh_frame*)
    }
}
