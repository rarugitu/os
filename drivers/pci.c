/*
 * pci.c — finding a device on PCI Express (PRD 0010 PCI-1, PCI-4, PCI-5)
 *
 * PCI Express is a bus that devices plug into: on a PC, graphics cards and
 * USB controllers; in a VM, the virtual ones. Every device ("function") has
 * 4 KiB of configuration space that says who it is and how to reach it:
 *
 *   offset 0x00  vendor ID, device ID     who made it (0xffff: nothing here)
 *   offset 0x04  command                  switch on memory access, DMA
 *   offset 0x08  class code               what it is: 0x0c0330 = USB 3 (xHCI)
 *   offset 0x0e  header type              bit 7: more functions in this device
 *   offset 0x10  BAR0                     where its registers appear in memory
 *
 * With ECAM ("enhanced configuration access"), all of that is plain memory:
 * function f of device d on bus b sits at ecam + (b << 20 | d << 15 | f << 12).
 * Where ECAM is comes from the boot info record (the firmware's ACPI MCFG
 * table, read by the EFI loader), or from the board header (QEMU virt). The
 * Pi 4 has no ECAM: board/rpi4-pcie.c starts its PCIe first, and shows us
 * one function's configuration space at a time (board_pcie_config).
 *
 * A BAR ("base address register") holds the address of the device's
 * registers. UEFI firmware has already chosen one: we keep it. Started
 * without firmware (QEMU's `make run`), it's 0, and we put the registers at
 * the start of the board's PCI memory window. (On the Pi, the CPU sees that
 * window at another address: BOARD_PCIE_CPU_OFFSET higher.)
 *
 * Read next: drivers/xhci.c, the USB controller we're looking for.
 * Reference: PCI Express Base Specification, chapter 7 (configuration space).
 */
#include <stdint.h>

#include "drivers/pci.h"
#include "board/board.h"
#include "efi/boot_info.h"
#include "kernel/kernel.h"

#define ECAM_BUS_SHIFT      20
#define ECAM_DEVICE_SHIFT   15
#define ECAM_FUNCTION_SHIFT 12
#define DEVICES_PER_BUS     32
#define FUNCTIONS           8
#define MAX_BUSES           16 /* plenty for a VM; keeps the scan short */

#define PCI_VENDOR_ID      0x00
#define PCI_DEVICE_ID      0x02
#define PCI_COMMAND        0x04
#define PCI_CLASS_REVISION 0x08 /* class code in bits 31:8, revision in 7:0 */
#define PCI_HEADER_TYPE    0x0e
#define PCI_BAR0           0x10
#define NO_DEVICE          0xffff
#define MULTI_FUNCTION     0x80
#define COMMAND_MEMORY     (1 << 1) /* respond to accesses to its BARs */
#define COMMAND_BUS_MASTER (1 << 2) /* allowed to read and write RAM itself (DMA) */
#define BAR_64BIT          0x4      /* the BAR's address continues in the next BAR */
#define BAR_TYPE_MASK      0x6
#define BAR_FLAGS_MASK     0xf
#ifndef BOARD_PCIE_CPU_OFFSET
#define BOARD_PCIE_CPU_OFFSET 0 /* the CPU sees PCIe addresses as they are */
#endif

/* Configuration space is read and written with accesses of exactly the
 * field's size, hence the volatile pointers of each width. */
static uint32_t read32(uint64_t address)
{
    return *(volatile uint32_t *)address;
}

static uint16_t read16(uint64_t address)
{
    return *(volatile uint16_t *)address;
}

static uint8_t read8(uint64_t address)
{
    return *(volatile uint8_t *)address;
}

#ifdef BOARD_PCIE_WINDOW /* only needed where we may choose BAR addresses ourselves */
static void write32(uint64_t address, uint32_t value)
{
    *(volatile uint32_t *)address = value;
}
#endif

/* Where configuration space is: from the boot info record, else the board.
 * (On the Pi: start PCIe, then buses 0 and 1, the controller and the VL805.) */
static int find_ecam(uint64_t *ecam, uint32_t *first_bus, uint32_t *last_bus,
                     const char **reason)
{
#ifdef BOARD_PCIE_CONTROLLER
    *ecam = 0;
    *first_bus = 0;
    *last_bus = 1;
    return board_pcie_start(reason);
#else
    (void)reason;
#endif
    const struct boot_info *info = boot_info();
    if (info && info->pcie_ecam) {
        *ecam = info->pcie_ecam;
        *first_bus = info->pcie_first_bus;
        *last_bus = info->pcie_last_bus;
        return 0;
    }
#ifdef BOARD_PCIE_ECAM
    *ecam = BOARD_PCIE_ECAM;
    *first_bus = 0;
    *last_bus = 0;
    return 0;
#else
    return -1;
#endif
}

/* Make sure BAR0 has an address (PCI-5), and return it, or 0 if it can't have one. */
static uint64_t set_up_bar0(uint64_t config)
{
    uint32_t low = read32(config + PCI_BAR0);
    int is_64bit = (low & BAR_TYPE_MASK) == BAR_64BIT;
    uint64_t address = low & ~(uint64_t)BAR_FLAGS_MASK;
    if (is_64bit) {
        address |= (uint64_t)read32(config + PCI_BAR0 + 4) << 32;
    }
    if (address == 0) {
#ifdef BOARD_PCIE_WINDOW
        address = BOARD_PCIE_WINDOW; /* nobody chose one: the start of the board's window */
        write32(config + PCI_BAR0, (uint32_t)address);
        if (is_64bit) {
            write32(config + PCI_BAR0 + 4, (uint32_t)(address >> 32));
        }
#else
        return 0;
#endif
    }
    /* Switch on memory access and DMA. (16-bit field, written as such.) */
    *(volatile uint16_t *)(config + PCI_COMMAND) |= COMMAND_MEMORY | COMMAND_BUS_MASTER;
    return address + BOARD_PCIE_CPU_OFFSET; /* where the CPU finds it */
}

/* Where a function's configuration space is (0: there's no such place). */
static uint64_t config_space(uint64_t ecam, uint32_t bus, uint32_t device, uint32_t function)
{
#ifdef BOARD_PCIE_CONTROLLER
    (void)ecam;
    return board_pcie_config(bus, device, function);
#else
    return ecam + ((uint64_t)bus << ECAM_BUS_SHIFT) + (device << ECAM_DEVICE_SHIFT) +
           (function << ECAM_FUNCTION_SHIFT);
#endif
}

int pci_find(uint32_t class_code, struct pci_device *found, const char **reason)
{
    uint64_t ecam;
    uint32_t first, last;
    *reason = 0;
    if (find_ecam(&ecam, &first, &last, reason) != 0) {
        return -1; /* no PCIe we can reach: say why, or nothing if there's none */
    }
    if (last >= first + MAX_BUSES) {
        last = first + MAX_BUSES - 1;
    }
    for (uint32_t bus = first; bus <= last; bus++) {
        for (uint32_t device = 0; device < DEVICES_PER_BUS; device++) {
            for (uint32_t function = 0; function < FUNCTIONS; function++) {
                uint64_t config = config_space(ecam, bus, device, function);
                if (!config || read16(config + PCI_VENDOR_ID) == NO_DEVICE) {
                    break; /* no function here, so no more in this device either */
                }
                if (read32(config + PCI_CLASS_REVISION) >> 8 == class_code) {
                    *found = (struct pci_device){bus, device, function,
                                                 read16(config + PCI_VENDOR_ID),
                                                 read16(config + PCI_DEVICE_ID), 0};
                    found->bar0 = set_up_bar0(config);
                    if (found->bar0 == 0) {
                        *reason = "its registers have no address";
                        return -1;
                    }
                    return 0;
                }
                if (function == 0 && !(read8(config + PCI_HEADER_TYPE) & MULTI_FUNCTION)) {
                    break; /* a single-function device */
                }
            }
        }
    }
    *reason = "none on the PCI bus";
    return -1;
}
