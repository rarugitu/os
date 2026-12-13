/*
 * loader.h — what efi/loader.c shares with efi/probe.c
 *
 * The loader prints on the firmware console and reads ACPI tables. The
 * debug-only probe (efi/probe.c, built with LOADER_DEBUG=1) needs the same
 * helpers, so they are declared here instead of being copied.
 *
 * ACPI fields are often not aligned to their size, so they are read byte by
 * byte (memcpy) instead of through pointers to wider types, which could
 * fault on an unaligned address.
 */
#ifndef EFI_LOADER_H
#define EFI_LOADER_H

#include <stdint.h>

#include "efi/efi.h"
#include "lib/string.h"

/* Set by efi_main(): the firmware's system table, the loader's starting point. */
extern struct efi_system_table *system_table;

/* printf-style output on the firmware console (and, with LOADER_DEBUG on
 * boards that ask for it, on the serial port too). */
void print(const char *format, ...);

/* The ACPI table with this 4-letter signature ("DBG2", "MCFG"...), or 0. */
const uint8_t *find_acpi_table(const char *signature);

/* The ACPI table list (XSDT), or 0 if the firmware published no ACPI tables. */
const uint8_t *find_xsdt(void);

#define ACPI_HEADER_SIZE 36 /* every ACPI table starts with 36 bytes of header */
#define ACPI_LENGTH      4  /* header: the table's length in bytes, signature included */

/* MCFG, where PCIe's configuration space is: after the header, 8 reserved
 * bytes, then one 16-byte entry per PCI segment: ECAM base address (8 bytes),
 * segment (2), first bus (1), last bus (1). */
#define MCFG_FIRST_ENTRY 44
#define MCFG_ENTRY_SIZE  16
#define MCFG_START_BUS   10
#define MCFG_END_BUS     11

/* MADT ("APIC"), the interrupt controller: after the header and 8 bytes,
 * entries of (type, length, ...). The three about the GIC, and where their
 * addresses are inside them (ACPI 6.5, 5.2.12.14-17). */
#define MADT_FIRST_ENTRY 44
#define MADT_GICC        0x0b /* one per core: its CPU interface */
#define MADT_GICD        0x0c /* the distributor, and the GIC's version */
#define MADT_GICR        0x0e /* a range of GICv3 redistributors */
#define GICC_BASE        32
#define GICC_GICR_BASE   60   /* GICv3, if there are no MADT_GICR entries */
#define GICD_BASE        8
#define GICD_VERSION     20
#define GICR_BASE        4

/* The Graphics Output Protocol's GUID (efi/loader.c). */
extern const uint8_t gop_guid[16];

static inline uint64_t read_u64(const void *p)
{
    uint64_t value;
    memcpy(&value, p, sizeof(value));
    return value;
}

static inline uint32_t read_u32(const void *p)
{
    uint32_t value;
    memcpy(&value, p, sizeof(value));
    return value;
}

static inline uint16_t read_u16(const void *p)
{
    uint16_t value;
    memcpy(&value, p, sizeof(value));
    return value;
}

/* The debug probe (efi/probe.c): prints what the firmware and the machine offer. */
void probe_machine(void);

#endif /* EFI_LOADER_H */
