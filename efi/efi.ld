/*
 * efi.ld — memory layout of the EFI loader (BOOTAA64.EFI)
 *
 * The loader is linked at address 0, so every address is also an offset in
 * the file, which is what the PE/COFF header in efi/header.S needs:
 *
 *   0x0000  headers (efi/header.S), padded to 4 KiB
 *   0x1000  .text   code, constants, and the embedded kernel image
 *           .data   variables, then .bss (zeroed by the firmware)
 *
 * Each section starts and ends on a 4 KiB boundary, as the header promises.
 * The padding is written inside the sections (`. = ALIGN(...)` before the
 * closing brace), so `objcopy -O binary` really puts it in the file.
 */

ENTRY(efi_main)

/* (Symbols starting with __efi_ are used by the header and by loader.c.) */

SECTIONS
{
    . = 0;
    .header : {
        KEEP(*(.text.header))
        . = ALIGN(4096);
    }

    __efi_text_start = .;
    .text : {
        *(.text .text.*)
        *(.rodata .rodata.*)
        . = ALIGN(4096);
    }
    __efi_text_size = . - __efi_text_start;

    __efi_data_start = .;
    .data : {
        *(.data .data.*)
        . = ALIGN(4096);
    }
    __efi_data_size = . - __efi_data_start;
    .bss (NOLOAD) : {
        *(.bss .bss.* COMMON)
        . = ALIGN(4096);
    }
    __efi_image_size = .;
    __efi_image_end = .;
    __efi_data_memory_size = . - __efi_data_start;

    /DISCARD/ : {
        *(.comment) *(.note*) *(.eh_frame*)
    }
}
