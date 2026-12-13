/*
 * parallels.h — facts about a Parallels Desktop virtual machine (Apple Silicon)
 *
 * Parallels doesn't publish its virtual hardware. These values were
 * reported by other hobby operating systems that boot on Parallels (see
 * PRD 0007) and are checked at boot: the EFI loader compares the UART
 * address with the one in the firmware's ACPI tables and stops with a clear
 * message if they differ (efi/loader.c). Only board headers may contain raw
 * hardware addresses like these (PRD 0006 COM-4).
 *
 * Memory map (the parts Heniek uses):
 *
 *   0x0201_0000  GICv3 interrupt controller (found in ACPI's MADT, PRD 0011)
 *   0x0211_0000  PL011 UART: the serial console (the same chip as QEMU virt)
 *   0x4000_0000  start of RAM, as on QEMU virt
 *   0x4008_0000  Heniek's kernel, copied here by the EFI loader
 *   0x4020_0000  user memory: the shell runs here (2 MiB)
 */
#ifndef BOARD_PARALLELS_H
#define BOARD_PARALLELS_H

/* PL011 UART registers. */
#define BOARD_UART_BASE 0x02110000UL

/* A virtual PL011 ignores the baud-rate divisor, so any plausible clock
 * works; we use QEMU's 24 MHz. */
#define BOARD_UART_CLOCK 24000000UL

/* The device area the MMU maps for the kernel: the 2 MiB block holding the UART. */
#define BOARD_DEVICE_BASE 0x02000000UL
#define BOARD_DEVICE_SIZE 0x00200000UL

/* RAM: where it starts, and the part Heniek relies on (the smallest VM
 * Parallels allows is larger than this). */
#define BOARD_RAM_BASE 0x40000000UL
#define BOARD_RAM_SIZE 0x08000000UL

/* An address the page tables leave unmapped, for the data-abort test. */
#define BOARD_UNMAPPED_ADDRESS 0x48000000UL

/* The screen (PRD 0009): the VM's window. The EFI loader asks the UEFI
 * firmware for its framebuffer and passes it in the boot info record. */
#define BOARD_SCREEN_FROM_BOOT_INFO 1

/* PSCI conduit (board/psci.c): Parallels' firmware tables say smc. */
#define BOARD_PSCI_USES_SMC 1

/* The firmware console of a Parallels VM is its window, not the serial port.
 * So a debug build of the EFI loader (LOADER_DEBUG=1) also echoes its report
 * to the serial port, where `make parallels` shows it and you can copy it. */
#define BOARD_LOADER_ECHO_SERIAL 1

#endif /* BOARD_PARALLELS_H */
