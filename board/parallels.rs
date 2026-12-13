//! parallels.rs — a Parallels Desktop virtual machine (Apple Silicon): its
//!                addresses, and its board functions
//!
//! Parallels doesn't publish its virtual hardware. These values were reported
//! by other hobby operating systems that boot on Parallels (see PRD 0007) and
//! are checked at boot: the EFI loader compares the UART address with the one
//! in the firmware's ACPI tables and stops with a clear message if they differ
//! (efi/loader.rs).
//!
//! Like QEMU's virt machine, Parallels gives us a PL011 UART and PSCI for
//! powering off and rebooting (board/psci.rs), so the board functions only
//! start the UART. What's different about Parallels is how Heniek gets started
//! at all: through UEFI firmware and an EFI loader (efi/), not by loading the
//! kernel directly.
//!
//! Memory map (the parts Heniek uses):
//!
//! ```text
//! 0x0201_0000  GICv3 interrupt controller (found in ACPI's MADT, PRD 0011)
//! 0x0211_0000  PL011 UART: the serial console (the same chip as QEMU virt)
//! 0x4000_0000  start of RAM, as on QEMU virt
//! 0x4008_0000  Heniek's kernel, copied here by the EFI loader
//! 0x4020_0000  user memory: the shell runs here (2 MiB)
//! ```
//!
//! Read next: efi/loader.rs.

use super::ScreenSource;
use crate::drivers::uart;

pub const NAME: &str = "parallels";

/// PL011 UART registers.
pub const UART_BASE: u64 = 0x0211_0000;

/// A virtual PL011 ignores the baud-rate divisor, so any plausible clock works;
/// we use QEMU's 24 MHz.
pub const UART_CLOCK: u64 = 24_000_000;

/// The device area the MMU maps for the kernel: the 2 MiB block holding the UART.
pub const DEVICE_BASE: u64 = 0x0200_0000;
pub const DEVICE_SIZE: u64 = 0x0020_0000;

/// RAM: where it starts, and the part Heniek relies on (the smallest VM
/// Parallels allows is larger than this).
pub const RAM_BASE: u64 = 0x4000_0000;
pub const RAM_SIZE: u64 = 0x0800_0000;

/// An address the page tables leave unmapped, for the data-abort test.
pub const UNMAPPED_ADDRESS: u64 = 0x4800_0000;

/// The screen (PRD 0009): the VM's window. The EFI loader asks the UEFI
/// firmware for its framebuffer and passes it in the boot info record.
pub const SCREEN: Option<ScreenSource> = Some(ScreenSource::BootInfo);

/// The GIC and PCIe come from ACPI's tables, through the EFI loader.
pub const GICD_BASE: Option<u64> = None;
pub const GICC_BASE: Option<u64> = None;
pub const GICR_BASE: Option<u64> = None;
pub const PCIE_ECAM: Option<u64> = None;
pub const PCIE_WINDOW: Option<u64> = None;
pub const PCIE_CPU_OFFSET: u64 = 0;

/// The firmware console of a Parallels VM is its window, not the serial port.
/// So a debug build of the EFI loader (LOADER_DEBUG=1) also echoes its report
/// to the serial port, where `make parallels` shows it and you can copy it.
pub const LOADER_ECHO_SERIAL: bool = true;

/// PSCI conduit (board/psci.rs): Parallels' firmware tables say smc.
pub fn psci_uses_smc() -> bool {
    true
}

pub fn init() {
    uart::init();
}

pub use super::psci::{power_off, reset};
