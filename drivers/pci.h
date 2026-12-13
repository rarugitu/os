/*
 * pci.h — finding devices on PCI Express (PRD 0010 PCI-1, PCI-4, PCI-5)
 *
 * drivers/pci.c scans the bus for a device of a given class and makes sure
 * its first memory window (BAR0) has an address and is switched on.
 * It runs once at boot, before the MMU is on.
 */
#ifndef DRIVERS_PCI_H
#define DRIVERS_PCI_H

#include <stdint.h>

#define PCI_CLASS_XHCI 0x0c0330 /* serial bus controller / USB / xHCI */

struct pci_device {
    uint32_t bus, device, function; /* where it is: printed as bb:dd.f */
    uint16_t vendor_id, device_id;  /* who made it, and which model */
    uint64_t bar0;                  /* its registers' address */
};

/* Find the first device of this class. Returns 0 and fills *found, or -1 if
 * there is none, or no PCIe on this board (then *reason says why, or is 0). */
int pci_find(uint32_t class_code, struct pci_device *found, const char **reason);

#endif /* DRIVERS_PCI_H */
