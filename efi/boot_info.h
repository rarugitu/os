/*
 * boot_info.h — what the EFI loader tells the kernel (PRD 0009 PAR-2, PAR-3)
 *
 * Once the loader has called ExitBootServices, the UEFI firmware is gone, and
 * the kernel can't ask it anything. So the loader writes down what it found
 * out (where the screen's framebuffer is, where PCIe's configuration space
 * is) in a small record, and passes the record's address to the kernel in x0.
 *
 * Where the record lives: on the 4 KiB page just below the kernel
 * (KERNEL_BASE - BOOT_INFO_BELOW_KERNEL), which the loader claims together
 * with the kernel's memory. The kernel believes x0 only if it holds exactly
 * that address AND the record starts with the magic "HENIEKBI" and has our
 * version. On a Raspberry Pi, or QEMU with `make run`, x0 holds something
 * else (the device tree's address, or 0), so those boards are unaffected.
 *
 * This header is shared: efi/loader.c fills the record in, and
 * kernel/boot_info.c reads it.
 */
#ifndef EFI_BOOT_INFO_H
#define EFI_BOOT_INFO_H

#include <stdint.h>

#define BOOT_INFO_MAGIC        "HENIEKBI" /* 8 bytes, no terminating zero stored */
#define BOOT_INFO_MAGIC_LENGTH 8
#define BOOT_INFO_VERSION      2    /* bump when the layout below changes (2: the GIC) */
#define BOOT_INFO_BELOW_KERNEL 4096 /* the record's page: just below the kernel */

/* How a framebuffer pixel is laid out in memory, as 4 bytes. */
#define BOOT_INFO_PIXELS_NONE 0 /* no framebuffer: the kernel stays serial-only */
#define BOOT_INFO_PIXELS_RGBX 1 /* byte 0 red, byte 1 green, byte 2 blue, byte 3 unused */
#define BOOT_INFO_PIXELS_BGRX 2 /* byte 0 blue, byte 1 green, byte 2 red, byte 3 unused */

struct boot_info {
    char magic[BOOT_INFO_MAGIC_LENGTH]; /* "HENIEKBI" */
    uint32_t version;                   /* BOOT_INFO_VERSION */
    uint32_t pixel_format;              /* BOOT_INFO_PIXELS_... */
    uint64_t framebuffer;               /* address of the top-left pixel */
    uint64_t framebuffer_size;          /* in bytes */
    uint32_t width;                     /* visible pixels per line */
    uint32_t height;                    /* visible lines */
    uint32_t pixels_per_line;           /* pixels from one line to the next (>= width) */
    uint32_t pcie_first_bus;            /* PCIe buses covered by the ECAM area (for 0010) */
    uint64_t pcie_ecam;                 /* PCIe configuration space (ECAM), or 0 if none */
    uint32_t pcie_last_bus;
    uint32_t gic_version; /* from ACPI's MADT (PRD 0011 GIC-3): 2, 3, or 0 if not said */
    uint64_t gicd;        /* the GIC's distributor, or 0 if no MADT */
    uint64_t gicc;        /* GICv2's CPU interface */
    uint64_t gicr;        /* GICv3's redistributors */
};

#endif /* EFI_BOOT_INFO_H */
