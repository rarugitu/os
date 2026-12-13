/*
 * rpi4.h — facts about the Raspberry Pi 4 Model B (BCM2711 chip)
 *
 * The same CPU core as our QEMU target (a Cortex-A72), but a different
 * memory map: RAM starts at 0, and the devices live near the top of the
 * first 4 GiB. These are "ARM physical" addresses. Broadcom's datasheet
 * lists "bus" addresses (0x7Exx_xxxx) instead: replace 0x7E with 0xFE.
 * Only the board headers may contain raw hardware addresses like these
 * (PRD 0006 COM-4).
 *
 * Memory map (the parts Heniek uses):
 *
 *   0x0000_0000  start of RAM; the firmware's spin table for the parked cores
 *   0x0008_0000  Heniek's kernel image is loaded here by the firmware
 *   0x0020_0000  user memory: the shell runs here (2 MiB)
 *   0xFD50_0000  the PCI Express controller (board/rpi4-pcie.c)
 *   0xFE00_0000  start of the peripherals (24 MiB, up to 0xFF7F_FFFF)
 *   0xFE00_B880    the mailbox to the GPU: used to ask for a screen
 *   0xFE10_0000    power management: the watchdog, used to reboot
 *   0xFE20_0000    GPIO: which function each pin has
 *   0xFE20_1000    PL011 UART0: the serial console, on GPIO 14 and 15
 *   0x6_0000_0000  PCI Express devices' registers (1 GiB window): the USB
 *                  controller (VL805) appears here
 *
 * Reference: "BCM2711 ARM Peripherals" (Raspberry Pi Ltd), chapters 5 and 11.
 */
#ifndef BOARD_RPI4_H
#define BOARD_RPI4_H

/* PL011 UART0 registers. The same UART chip as QEMU's virt machine. */
#define BOARD_UART_BASE 0xFE201000UL

/* The UART's input clock in Hz. On the Pi it's set by the firmware; our
 * config.txt pins it to 48 MHz (init_uart_clock=48000000, PRD 0004 D2). */
#define BOARD_UART_CLOCK 48000000UL

/* The mailbox between the ARM cores and the VideoCore GPU (drivers/mailbox.c). */
#define BOARD_MAILBOX_BASE 0xFE00B880UL

/* The screen (PRD 0009): its framebuffer comes from the GPU, through the
 * mailbox (drivers/framebuffer.c). */
#define BOARD_SCREEN_FROM_MAILBOX 1

/* GPIO registers: pin functions and pull-up/down resistors. */
#define BOARD_GPIO_BASE 0xFE200000UL

/* Power management block, which holds the watchdog (drivers/watchdog.c). */
#define BOARD_WATCHDOG_BASE 0xFE100000UL

/* The device area the MMU maps for the kernel: all 24 MiB of peripherals,
 * as twelve 2 MiB blocks (PRD 0004 RPI-2a). */
#define BOARD_DEVICE_BASE 0xFE000000UL
#define BOARD_DEVICE_SIZE 0x01800000UL

/* The "spin table": one 8-byte slot per core, core 0's first. The firmware
 * keeps cores 1-3 waiting in a loop that reads their slots (0xE0, 0xE8,
 * 0xF0), and jumps to the address one holds once it's not 0. As in the
 * Pi's device tree, "cpu-release-addr". */
#define BOARD_SPIN_TABLE 0xD8UL
#define BOARD_CORES      4

/* The GIC-400 interrupt controller, a GICv2 (PRD 0011 GIC-3). It's just past
 * the device area, so drivers/gic.c maps its CPU interface itself. */
#define BOARD_GICD_BASE 0xFF841000UL
#define BOARD_GICC_BASE 0xFF842000UL

/* PCI Express (PRD 0010 PCI-2). The USB sockets belong to a VL805 USB
 * controller on PCIe, which Heniek starts itself (board/rpi4-pcie.c). The
 * CPU reaches PCIe addresses 0xC000_0000.. through its window at
 * 0x6_0000_0000.. (1 GiB), as in the Pi's device tree. drivers/pci.c gives
 * the VL805's registers the PCIe address BOARD_PCIE_WINDOW; the CPU finds
 * them BOARD_PCIE_CPU_OFFSET higher. */
#define BOARD_PCIE_CONTROLLER  0xFD500000UL
#define BOARD_PCIE_WINDOW      0xC0000000UL  /* PCIe side */
#define BOARD_PCIE_WINDOW_SIZE 0x40000000UL
#define BOARD_PCIE_CPU_OFFSET  (0x600000000UL - BOARD_PCIE_WINDOW)

/* RAM: where it starts, and the part Heniek relies on (every Pi 4 has at
 * least 1 GiB). */
#define BOARD_RAM_BASE 0x00000000UL
#define BOARD_RAM_SIZE 0x40000000UL

/* An address the page tables leave unmapped, used by the data-abort test
 * (KERNEL_TEST=abort): just past the user block. */
#define BOARD_UNMAPPED_ADDRESS 0x00400000UL

#endif /* BOARD_RPI4_H */
