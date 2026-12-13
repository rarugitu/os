/*
 * user_image.S — glue the shell's bytes into the kernel image
 *
 * The shell is built as its own program. The Makefile turns it into a
 * flat binary (build/<board>/user.bin) and passes that file's name as
 * USER_IMAGE_PATH. The `.incbin` directive below copies the file, byte for
 * byte, into this spot of the kernel's read-only data, between two labels
 * that C code can see (kernel/user_loader.c).
 *
 * At run time the kernel copies these bytes into user memory before
 * starting the shell.
 */
    .section .rodata.user_image, "a"   // read-only data ("a" = allocated in memory)
    .balign 16
    .global user_image_start
user_image_start:
    .incbin USER_IMAGE_PATH             // the whole of user.bin
    .global user_image_end
user_image_end:
