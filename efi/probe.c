/*
 * probe.c — a debug report of what the firmware and the machine offer
 *
 * Built only with `make ... LOADER_DEBUG=1`. Before the loader does
 * anything else, it prints what Heniek's screen and USB drivers will need
 * to know about this machine (PRDs 0009 and 0010):
 *
 *   1. the ACPI tables the firmware published (MCFG, DBG2, ...),
 *   2. the screen modes of the Graphics Output Protocol (GOP), the current
 *      one, and where its framebuffer is,
 *   3. every PCI device, found through the ACPI MCFG table, with its class
 *      ("USB controller", "display", ...) and first memory window (BAR),
 *   4. for each USB 3 (xHCI) controller: its ports, and the speed of every
 *      device plugged in, read from the port status registers.
 *
 * It only reads: it never changes a mode, a device or a register. Nothing
 * here runs in normal builds, so it doesn't count towards the loader's size.
 *
 * Read next: efi/loader.c, which calls probe_machine().
 * References: ACPI 6.5 (MCFG: PCI Firmware Spec 3.3, section 4.1.2), UEFI 2.10
 * section 12.9 (GOP), PCI Express Base Spec (configuration space), xHCI 1.2
 * sections 5.3 (capability registers) and 5.4.8 (PORTSC).
 */
#include <stdint.h>

#include "efi/efi.h"
#include "efi/loader.h"

/* GOP's GUID, as bytes in memory (9042a9de-23dc-4a38-96fb-7aded080516a). */
static const uint8_t gop_guid[16] = {0xde, 0xa9, 0x42, 0x90, 0xdc, 0x23, 0x38, 0x4a,
                                     0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a};

/* MCFG: after the header, 8 reserved bytes, then one 16-byte entry per
 * PCI segment: ECAM base address (8), segment (2), first bus, last bus. */
#define MCFG_FIRST_ENTRY 44
#define MCFG_ENTRY_SIZE  16
#define MCFG_START_BUS   10
#define MCFG_END_BUS     11

/* ECAM ("enhanced configuration access"): each PCI function's 4 KiB of
 * configuration registers sit at base + (bus << 20 | device << 15 | function << 12). */
#define ECAM_BUS_SHIFT      20
#define ECAM_DEVICE_SHIFT   15
#define ECAM_FUNCTION_SHIFT 12
#define PCI_DEVICES         32
#define PCI_FUNCTIONS       8
#define PCI_VENDOR_ID       0x00 /* 0xffff: nothing here */
#define PCI_DEVICE_ID       0x02
#define PCI_CLASS           0x08 /* revision (8 bits), then class code (24 bits) */
#define PCI_HEADER_TYPE     0x0e /* bit 7: the device has more than one function */
#define PCI_BAR0            0x10
#define PCI_NO_DEVICE       0xffff
#define PCI_MULTI_FUNCTION  0x80
#define PCI_BAR_64BIT       0x04 /* BAR type bits: a 64-bit address in two BARs */
#define PCI_BAR_TYPE_MASK   0x06
#define PCI_BAR_FLAGS_MASK  0x0f
#define PCI_CLASS_XHCI      0x0c0330 /* serial bus / USB / xHCI */
#define PROBE_MAX_BUSES     16       /* enough for a VM; keeps the scan quick */

/* xHCI registers (xHCI 1.2, sections 5.3 and 5.4). */
#define XHCI_CAPLENGTH       0x00 /* byte: where the operational registers start */
#define XHCI_HCSPARAMS1      0x04 /* bits 31..24: number of ports */
#define XHCI_HCCPARAMS1      0x10 /* bits 31..16: first extended capability (in dwords) */
#define XHCI_PORTS_SHIFT     24
#define XHCI_XECP_SHIFT      16
#define XHCI_PORTSC_BASE     0x400 /* operational: the first port's status register */
#define XHCI_PORT_STRIDE     0x10
#define PORTSC_CONNECTED     (1u << 0)
#define PORTSC_SPEED_SHIFT   10
#define PORTSC_SPEED_MASK    0xf
#define XHCI_CAP_ID_LEGACY   1      /* extended capability: "USB legacy support" */
#define XHCI_LEGACY_BIOS     (1u << 16) /* the firmware owns the controller */
#define XHCI_LEGACY_OS       (1u << 24) /* the OS owns it */
#define BYTE_MASK            0xff

/* Device registers must be read with one access of the right size, never
 * byte by byte (memcpy): "volatile" makes the compiler do exactly that. */
static uint32_t mmio32(uint64_t address)
{
    return *(volatile uint32_t *)address;
}

static uint16_t mmio16(uint64_t address)
{
    return *(volatile uint16_t *)address;
}

static uint8_t mmio8(uint64_t address)
{
    return *(volatile uint8_t *)address;
}

/* A USB speed number from a port's status register, as text. (A function,
 * not an array of strings: an array of pointers would hold absolute
 * addresses, which the loader can't have; see EFI_CFLAGS in the Makefile.) */
static const char *speed_name(uint32_t speed)
{
    switch (speed) {
    case 1:
        return "full (12 Mb/s)";
    case 2:
        return "low (1.5 Mb/s)";
    case 3:
        return "high (480 Mb/s)";
    case 4:
        return "super (5 Gb/s)";
    case 5:
        return "super+ (10 Gb/s)";
    default:
        return "unknown";
    }
}

static const char *pixel_format_name(uint32_t format)
{
    switch (format) {
    case EFI_PIXEL_RGBX:
        return "RGBX";
    case EFI_PIXEL_BGRX:
        return "BGRX";
    case EFI_PIXEL_BIT_MASK:
        return "bit masks";
    default:
        return "no framebuffer (BLT only)";
    }
}

static const char *pci_class_name(uint32_t class_code)
{
    switch (class_code >> 16) { /* the base class: the top byte */
    case 0x01:
        return "storage";
    case 0x02:
        return "network";
    case 0x03:
        return "display";
    case 0x04:
        return "multimedia";
    case 0x06:
        return "bridge";
    case 0x09:
        return "input";
    case 0x0c:
        return class_code == PCI_CLASS_XHCI ? "USB 3 controller (xHCI)" : "serial bus";
    default:
        return "other";
    }
}

/* 1. The ACPI tables: just their 4-letter signatures. */
static void probe_acpi(void)
{
    const uint8_t *xsdt = find_xsdt();
    if (!xsdt) {
        print("ACPI: no tables\n");
        return;
    }
    print("ACPI tables:");
    uint32_t length = read_u32(xsdt + ACPI_LENGTH);
    for (uint32_t offset = ACPI_HEADER_SIZE; offset + 8 <= length; offset += 8) {
        const char *table = (const char *)read_u64(xsdt + offset);
        print(" %c%c%c%c", table[0], table[1], table[2], table[3]);
    }
    print("\n");
}

/* 2. The screen, as the firmware's Graphics Output Protocol describes it. */
static void probe_screen(void)
{
    struct efi_gop *gop = 0;
    efi_status status =
        system_table->boot_services->locate_protocol(gop_guid, 0, (void **)&gop);
    if (status != EFI_SUCCESS || !gop) {
        print("Screen: no GOP (status %lx)\n", status);
        return;
    }
    struct efi_gop_mode *mode = gop->current;
    print("Screen: mode %u of %u: %ux%u, %s, %u pixels per line\n", mode->mode,
          mode->max_mode, mode->info->width, mode->info->height,
          pixel_format_name(mode->info->pixel_format), mode->info->pixels_per_line);
    print("  framebuffer at %lx, %lu bytes\n", mode->framebuffer_base,
          mode->framebuffer_size);
    for (uint32_t number = 0; number < mode->max_mode; number++) {
        uint64_t size;
        struct efi_gop_mode_info *info;
        if (gop->query_mode(gop, number, &size, &info) == EFI_SUCCESS) {
            print("  mode %u: %ux%u %s\n", number, info->width, info->height,
                  pixel_format_name(info->pixel_format));
        }
    }
}

/* 4. An xHCI controller's ports, and what's plugged into them. */
static void probe_xhci(uint64_t base)
{
    uint32_t caplength = mmio8(base + XHCI_CAPLENGTH);
    uint32_t ports = mmio32(base + XHCI_HCSPARAMS1) >> XHCI_PORTS_SHIFT;
    uint32_t xecp = mmio32(base + XHCI_HCCPARAMS1) >> XHCI_XECP_SHIFT;
    print("    xHCI: %u ports\n", ports);
    for (uint32_t port = 0; port < ports; port++) {
        uint32_t status = mmio32(base + caplength + XHCI_PORTSC_BASE + port * XHCI_PORT_STRIDE);
        if (status & PORTSC_CONNECTED) {
            uint32_t speed = (status >> PORTSC_SPEED_SHIFT) & PORTSC_SPEED_MASK;
            print("    port %u: a device, %s speed (PORTSC %x)\n", port + 1, speed_name(speed),
                  status);
        }
    }
    /* The "USB legacy support" capability says who owns the controller now. */
    while (xecp) {
        uint32_t value = mmio32(base + xecp * 4);
        if ((value & BYTE_MASK) == XHCI_CAP_ID_LEGACY) {
            print("    owner: firmware %s, OS %s\n", (value & XHCI_LEGACY_BIOS) ? "yes" : "no",
                  (value & XHCI_LEGACY_OS) ? "yes" : "no");
        }
        uint32_t next = (value >> 8) & BYTE_MASK;
        xecp = next ? xecp + next : 0;
    }
}

/* The address in a device's first memory window (BAR0), without its flag bits. */
static uint64_t pci_bar0(uint64_t config)
{
    uint32_t low = mmio32(config + PCI_BAR0);
    uint64_t address = low & ~(uint64_t)PCI_BAR_FLAGS_MASK;
    if ((low & PCI_BAR_TYPE_MASK) == PCI_BAR_64BIT) {
        address |= (uint64_t)mmio32(config + PCI_BAR0 + 4) << 32;
    }
    return address;
}

/* 3. Every PCI function on the first few buses of each segment. */
static void probe_pci(void)
{
    const uint8_t *mcfg = find_acpi_table("MCFG");
    if (!mcfg) {
        print("PCI: no MCFG table\n");
        return;
    }
    uint32_t length = read_u32(mcfg + ACPI_LENGTH);
    for (uint32_t entry = MCFG_FIRST_ENTRY; entry + MCFG_ENTRY_SIZE <= length;
         entry += MCFG_ENTRY_SIZE) {
        uint64_t ecam = read_u64(mcfg + entry);
        uint32_t first = mcfg[entry + MCFG_START_BUS];
        uint32_t last = mcfg[entry + MCFG_END_BUS];
        print("PCI: ECAM at %lx, buses %u-%u\n", ecam, first, last);
        if (last >= first + PROBE_MAX_BUSES) {
            last = first + PROBE_MAX_BUSES - 1;
        }
        for (uint32_t bus = first; bus <= last; bus++) {
            for (uint32_t device = 0; device < PCI_DEVICES; device++) {
                for (uint32_t function = 0; function < PCI_FUNCTIONS; function++) {
                    uint64_t config = ecam + ((uint64_t)bus << ECAM_BUS_SHIFT) +
                                      (device << ECAM_DEVICE_SHIFT) +
                                      (function << ECAM_FUNCTION_SHIFT);
                    uint16_t vendor = mmio16(config + PCI_VENDOR_ID);
                    if (vendor == PCI_NO_DEVICE) {
                        if (function == 0) {
                            break; /* no function 0: no device at all */
                        }
                        continue;
                    }
                    uint32_t class_code = mmio32(config + PCI_CLASS) >> 8;
                    uint64_t bar0 = pci_bar0(config);
                    print("  %02x:%02x.%u %04x:%04x class %06x %s, BAR0 %lx\n", bus, device,
                          function, vendor, mmio16(config + PCI_DEVICE_ID),
                          class_code, pci_class_name(class_code), bar0);
                    if (class_code == PCI_CLASS_XHCI && bar0) {
                        probe_xhci(bar0);
                    }
                    if (function == 0 && !(mmio8(config + PCI_HEADER_TYPE) & PCI_MULTI_FUNCTION)) {
                        break; /* a single-function device */
                    }
                }
            }
        }
    }
}

void probe_machine(void)
{
    print("---- Heniek loader probe (LOADER_DEBUG) ----\n");
    probe_acpi();
    probe_screen();
    probe_pci();
    print("---- end of probe ----\n");
}
