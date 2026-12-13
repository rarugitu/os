/*
 * header.S — the file header that makes BOOTAA64.EFI an EFI application
 *
 * UEFI runs programs in the PE/COFF format, the format of Windows .exe
 * files. A PE/COFF file starts with headers that tell the loader how big
 * the program is, where its code and data are, and where to start. Real
 * projects let a Windows-style linker write them. We write them by hand,
 * field by field, like Linux does for its arm64 kernel image: that way any
 * ELF toolchain can build the loader (`objcopy -O binary` turns it into
 * the final file), and you can see that "an EFI application" is just a
 * file with this header in front (PRD 0007, D3).
 *
 * efi/efi.ld places this header at offset 0, then .text and .data at 4 KiB
 * boundaries. Because the file is linked at address 0 and every section
 * starts at the same offset in the file as in memory, a "relative virtual
 * address" (RVA) in the fields below is simply the symbol's address.
 *
 * The program has no relocations: the code only uses PC-relative
 * addressing (adrp/add), so the firmware can load it anywhere.
 *
 * Read next: efi/loader.c.
 * Reference: Microsoft "PE Format" specification; Linux arch/arm64/kernel/efi-header.S.
 */

.equ DOS_HEADER_PE_OFFSET, 0x3c     // where the DOS header stores the PE header's offset
.equ MACHINE_ARM64, 0xaa64          // "this code is for AArch64"
.equ PE32_PLUS_MAGIC, 0x20b         // "64-bit optional header follows"
.equ CHARACTERISTICS, 0x206         // executable; line numbers and debug info stripped
.equ SUBSYSTEM_EFI_APPLICATION, 10
.equ ALIGNMENT, 4096                // sections start on 4 KiB boundaries, in memory and in the file
.equ SECTION_TEXT_FLAGS, 0x60000020 // code, executable, readable
.equ SECTION_DATA_FLAGS, 0xc0000040 // initialized data, readable, writable
.equ NUMBER_OF_DATA_DIRECTORIES, 6  // all empty: no imports, exports or relocations

    .section .text.header, "a"
    .global efi_image_start
efi_image_start:

/* ---- The DOS header: a relic from 1981 that every PE file still starts with.
 * Only two things in it matter: the "MZ" signature and, at offset 0x3c,
 * where the real (PE) header is. */
    .ascii  "MZ"
    .skip   DOS_HEADER_PE_OFFSET - 2
    .long   pe_header - efi_image_start

/* ---- The PE signature and COFF file header. */
pe_header:
    .ascii  "PE\0\0"
    .short  MACHINE_ARM64
    .short  2                               // number of sections: .text and .data
    .long   0                               // time stamp (0 keeps builds reproducible)
    .long   0                               // symbol table: none
    .long   0                               // number of symbols
    .short  section_table - optional_header // size of the optional header
    .short  CHARACTERISTICS

/* ---- The "optional" header (required for programs): sizes and the entry point. */
optional_header:
    .short  PE32_PLUS_MAGIC
    .byte   0, 0                            // linker version: unused
    .long   __efi_text_size                 // size of code
    .long   __efi_data_size                 // size of initialized data
    .long   0                               // size of uninitialized data (inside .data here)
    .long   efi_main                        // entry point (RVA): the C function in loader.c
    .long   __efi_text_start                // where the code starts (RVA)
    .quad   0                               // preferred load address: none, load anywhere
    .long   ALIGNMENT                       // section alignment in memory
    .long   ALIGNMENT                       // section alignment in the file
    .short  0, 0, 0, 0, 0, 0                // OS, image and subsystem versions: unused
    .long   0                               // reserved
    .long   __efi_image_size                // size of the whole image in memory
    .long   __efi_text_start                // size of all headers (rounded up)
    .long   0                               // checksum: not checked for EFI programs
    .short  SUBSYSTEM_EFI_APPLICATION
    .short  0                               // DLL characteristics: none
    .quad   0, 0, 0, 0                      // stack and heap sizes: the firmware decides
    .long   0                               // loader flags: reserved
    .long   NUMBER_OF_DATA_DIRECTORIES
    .quad   0, 0, 0, 0, 0, 0                // the (empty) data directories

/* ---- The section table: where each part of the program goes. */
section_table:
    .ascii  ".text\0\0\0"                   // names are exactly 8 bytes
    .long   __efi_text_size                 // size in memory
    .long   __efi_text_start                // address in memory (RVA)
    .long   __efi_text_size                 // size in the file
    .long   __efi_text_start                // offset in the file (the same: see above)
    .long   0, 0                            // relocations, line numbers: none
    .short  0, 0
    .long   SECTION_TEXT_FLAGS

    .ascii  ".data\0\0\0"
    .long   __efi_data_memory_size          // size in memory: includes the zeroed .bss
    .long   __efi_data_start
    .long   __efi_data_size                 // size in the file: only the initialized part
    .long   __efi_data_start
    .long   0, 0
    .short  0, 0
    .long   SECTION_DATA_FLAGS
