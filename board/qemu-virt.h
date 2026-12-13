/*
 * qemu-virt.h — addresses and constants for QEMU's "virt" machine
 *
 * "virt" is a made-up machine that QEMU provides for running ARM operating
 * systems. It isn't a real board, which makes it simple and well
 * documented. These numbers come from QEMU's source (hw/arm/virt.c) and
 * from the device tree QEMU generates (try: qemu-system-aarch64 -M virt,
 * dumpdtb=virt.dtb, then dtc -I dtb virt.dtb).
 *
 * Only this file and board/rpi4.h may contain raw hardware addresses
 * (PRD 0006 COM-4).
 *
 * Memory map (the parts Heniek uses):
 *
 *   0x0000_0000  flash memory (unused)
 *   0x0800_0000  GIC interrupt controller (PRD 0011)
 *   0x0900_0000  PL011 UART: the serial console
 *   0x4000_0000  start of RAM (128 MiB with -m 128M)
 *   0x4008_0000  Heniek's kernel image is loaded here (see linker.ld)
 *   0x4020_0000  user memory: the shell runs here (2 MiB, from M3)
 *   0x4800_0000  end of RAM: nothing is here, so accessing it faults
 */
#ifndef BOARD_QEMU_VIRT_H
#define BOARD_QEMU_VIRT_H

/* PL011 UART registers start here. */
#define BOARD_UART_BASE 0x09000000UL

/* The UART's input clock in Hz (QEMU's "apb-pclk" is 24 MHz). Used to work
 * out the baud-rate divisor; QEMU ignores the baud rate anyway. */
#define BOARD_UART_CLOCK 24000000UL

/* The device area the MMU maps for the kernel (M3): one 2 MiB block
 * holding the UART. Must be a multiple of 2 MiB and 2 MiB aligned. */
#define BOARD_DEVICE_BASE 0x09000000UL
#define BOARD_DEVICE_SIZE 0x00200000UL

/* RAM: where it starts and how big it is. */
#define BOARD_RAM_BASE 0x40000000UL
#define BOARD_RAM_SIZE 0x08000000UL /* 128 MiB */

/* An address with no RAM or device behind it, used by the data-abort test
 * (KERNEL_TEST=abort): the first byte after the end of RAM. */
#define BOARD_UNMAPPED_ADDRESS 0x48000000UL

/* The screen (PRD 0009): started through the EFI loader with UEFI firmware
 * and a display (`-device ramfb`), the loader passes the framebuffer in its
 * boot info record. Started with `make run`, there's no record: serial only. */
#define BOARD_SCREEN_FROM_BOOT_INFO 1

/* PCI Express (PRD 0010): where configuration space is (ECAM), and the
 * memory window for devices' registers. Through the EFI loader, the
 * firmware's own values in the boot info record are used instead. */
/* The GIC (PRD 0011): GICv2 by default; with -M virt,gic-version=3 the
 * redistributors take GICC's place. drivers/gic.c asks the CPU which one. */
#define BOARD_GICD_BASE 0x08000000UL
#define BOARD_GICC_BASE 0x08010000UL
#define BOARD_GICR_BASE 0x080A0000UL

#define BOARD_PCIE_ECAM   0x4010000000UL
#define BOARD_PCIE_WINDOW 0x10000000UL

/* PSCI conduit (board/psci.c): QEMU answers smc when the machine starts at
 * EL2 (-M virt,virtualization=on), and hvc when it starts at EL1. */
#define BOARD_PSCI_USES_SMC (kernel_boot_el == 2)

#endif /* BOARD_QEMU_VIRT_H */
