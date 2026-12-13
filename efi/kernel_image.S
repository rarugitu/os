/*
 * kernel_image.S — glue the kernel's bytes into the EFI loader
 *
 * The same trick the kernel uses to carry the shell (kernel/user_image.S):
 * the Makefile passes the path of the flat kernel binary as
 * KERNEL_IMAGE_PATH, and `.incbin` copies the file, byte for byte, between
 * two labels that efi/loader.c can see. So BOOTAA64.EFI contains
 * kernel.bin, which contains user.bin, like a set of Russian dolls.
 */
    .section .rodata.kernel_image, "a"
    .balign 16
    .global kernel_image_start
kernel_image_start:
    .incbin KERNEL_IMAGE_PATH
    .global kernel_image_end
kernel_image_end:
