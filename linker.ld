/*
 * linker.ld — where every part of Heniek goes in memory
 *
 * The compiler turns each .c and .S file into an object file containing
 * "sections": .text (machine code), .rodata (read-only data such as
 * strings), .data (variables with an initial value) and .bss (variables
 * that start at zero). The linker glues all of them together, and this
 * script tells it where in memory each section goes.
 *
 * The kernel starts at KERNEL_BASE, an address the Makefile passes in with
 * --defsym, because every board loads us somewhere else (PRD 0006 LAY-5):
 *   qemu-virt  0x40080000  (RAM starts at 0x40000000)
 *   rpi4       0x80000     (RAM starts at 0)
 *
 * The resulting layout, from low to high addresses:
 *
 *   KERNEL_BASE  .text    code; _start from cpu/boot.S comes first
 *                .rodata  constants and strings (read-only, right after the code)
 *   (next page)  .data    initialized variables (Heniek has almost none)
 *                .bss     zeroed variables: page tables, panic stack, ...
 *   (next page)  guard    one unused page below the stack (see PRD 0005 MMU-7)
 *                stack    16 KiB kernel stack, growing downwards
 *
 * The writable part (.data, .bss, stack) starts on a new 4 KiB page, so
 * that once the MMU is on (M3) it can get different permissions from the
 * read-only part: code and constants can't be written, and variables can't
 * be executed ("W^X": write XOR execute). Constants share the code's pages:
 * giving them their own page would cost up to 4 KiB of padding in the image.
 *
 * User memory (M3) is a separate 2 MiB block at USER_BASE, also passed in
 * by the Makefile; the shell is linked to run there by user/user.ld.
 *
 * Symbols defined here (like __bss_start) are just addresses; C and
 * assembly code can use them to find these places.
 *
 * Read next: cpu/boot.S.
 */

ENTRY(_start)   /* the first instruction to run, recorded in the ELF file */

/*
 * "Program headers" describe the chunks a loader must put in memory, with
 * their permissions: R = read, W = write, X = execute.
 */
PHDRS
{
    text   PT_LOAD FLAGS(5);   /* R-X: code and constants */
    data   PT_LOAD FLAGS(6);   /* RW-: variables */
}

SECTIONS
{
    . = KERNEL_BASE;           /* "." is the current address */
    __kernel_start = .;

    .text : {
        KEEP(*(.text.boot))    /* _start must be the very first byte (BOOT-1) */
        *(.text .text.*)
    } :text

    .rodata : {
        *(.rodata .rodata.*)
    } :text
    __readonly_end = .;        /* end of code + constants */

    . = ALIGN(4096);
    __data_start = .;
    .data : {
        *(.data .data.*)
    } :data

    /* NOLOAD: .bss takes up memory but no space in the image file. */
    .bss (NOLOAD) : ALIGN(16) {
        __bss_start = .;
        *(.bss .bss.* COMMON)
        . = ALIGN(16);         /* boot.S zeroes it 16 bytes at a time */
        __bss_end = .;
    } :data

    /* Memory shared with devices (the USB controller's rings and buffers,
     * PRD 0010): whole pages of their own, which cpu/mmu.rs maps uncached.
     * NOLOAD and not zeroed at boot: drivers/xhci.rs clears what it uses. */
    .dma (NOLOAD) : ALIGN(4096) {
        __dma_start = .;
        *(.dma .dma.*)
        . = ALIGN(4096);
        __dma_end = .;
    } :data

    /* The kernel stack, with an unused "guard page" below it. */
    . = ALIGN(4096);
    __stack_guard_page = .;
    . += 4096;
    __kernel_stack_bottom = .;
    . += 16384;
    __kernel_stack_top = .;    /* the stack starts here and grows down */

    __kernel_end = .;

    __user_base = USER_BASE;   /* where the shell runs (see kernel/user_loader.c) */

    /* Safety checks, done by the linker: a wrong USER_BASE for a new board
     * fails the build instead of silently weakening isolation (cpu/mmu.c
     * maps the user area as one 2 MiB block, which would otherwise
     * replace part of the kernel's mappings). */
    ASSERT(USER_BASE % 0x200000 == 0, "USER_BASE must be 2 MiB aligned")
    ASSERT(USER_BASE >= (__kernel_start - __kernel_start % 0x200000) + 0x200000,
           "USER_BASE must be above the kernel's 2 MiB block")
    ASSERT(__kernel_end <= USER_BASE, "the kernel (with its .dma pages) runs into user memory")

    /* Bookkeeping sections the compiler adds that we don't need at run time. */
    /DISCARD/ : {
        *(.comment) *(.note*) *(.eh_frame*)
    }
}
