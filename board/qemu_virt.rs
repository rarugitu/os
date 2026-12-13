//! qemu_virt.rs — QEMU's "virt" machine: its addresses, and its board functions
//!
//! "virt" is a made-up machine that QEMU provides for running ARM operating
//! systems. It isn't a real board, which makes it simple and well documented.
//! These numbers come from QEMU's source (hw/arm/virt.c) and from the device
//! tree QEMU generates (try: qemu-system-aarch64 -M virt,dumpdtb=virt.dtb, then
//! dtc -I dtb virt.dtb).
//!
//! QEMU's virt machine needs almost nothing from us: its UART works as soon as
//! we configure it, and powering off and rebooting go through PSCI, which QEMU
//! implements itself (board/psci.rs).
//!
//! Memory map (the parts Heniek uses):
//!
//! ```text
//! 0x0800_0000  GIC interrupt controller (PRD 0011)
//! 0x0900_0000  PL011 UART: the serial console
//! 0x4000_0000  start of RAM (128 MiB with -m 128M)
//! 0x4008_0000  Heniek's kernel image is loaded here (see linker.ld)
//! 0x4020_0000  user memory: the shell runs here (2 MiB, from M3)
//! 0x4800_0000  end of RAM: nothing is here, so accessing it faults
//! ```
//!
//! Read next: board/psci.rs, then drivers/uart.rs.

use super::ScreenSource;
use crate::drivers::uart;

/// Short machine name.
pub const NAME: &str = "qemu-virt";

/// PL011 UART registers start here.
pub const UART_BASE: u64 = 0x0900_0000;

/// The UART's input clock in Hz (QEMU's "apb-pclk" is 24 MHz). Used to work out
/// the baud-rate divisor; QEMU ignores the baud rate anyway.
pub const UART_CLOCK: u64 = 24_000_000;

/// The device area the MMU maps for the kernel: one 2 MiB block holding the
/// UART. Must be a multiple of 2 MiB and 2 MiB aligned.
pub const DEVICE_BASE: u64 = 0x0900_0000;
pub const DEVICE_SIZE: u64 = 0x0020_0000;

/// RAM: where it starts and how big it is (128 MiB).
pub const RAM_BASE: u64 = 0x4000_0000;
pub const RAM_SIZE: u64 = 0x0800_0000;

/// An address with no RAM or device behind it, used by the data-abort test
/// (KERNEL_TEST=abort): the first byte after the end of RAM.
pub const UNMAPPED_ADDRESS: u64 = 0x4800_0000;

/// The screen (PRD 0009): started through the EFI loader with UEFI firmware and
/// a display (`-device ramfb`), the loader passes the framebuffer in its boot
/// info record. Started with `make run`, there's no record: serial only.
pub const SCREEN: Option<ScreenSource> = Some(ScreenSource::BootInfo);

/// The GIC (PRD 0011): GICv2 by default; with -M virt,gic-version=3 the
/// redistributors take GICC's place. drivers/gic.rs asks the CPU which one.
pub const GICD_BASE: Option<u64> = Some(0x0800_0000);
pub const GICC_BASE: Option<u64> = Some(0x0801_0000);
pub const GICR_BASE: Option<u64> = Some(0x080A_0000);

/// PCI Express (PRD 0010): where configuration space is (ECAM), and the memory
/// window for devices' registers. Through the EFI loader, the firmware's own
/// values in the boot info record are used instead. The CPU sees PCIe
/// addresses as they are (offset 0).
pub const PCIE_ECAM: Option<u64> = Some(0x40_1000_0000);
pub const PCIE_WINDOW: Option<u64> = Some(0x1000_0000);
pub const PCIE_CPU_OFFSET: u64 = 0;

/// The firmware console of QEMU with UEFI firmware is the serial port already,
/// so a debug build of the EFI loader (LOADER_DEBUG=1) doesn't echo to it.
pub const LOADER_ECHO_SERIAL: bool = false;

/// PSCI conduit (board/psci.rs): QEMU answers smc when the machine starts at
/// EL2 (-M virt,virtualization=on), and hvc when it starts at EL1.
pub fn psci_uses_smc() -> bool {
    crate::boot_el() == 2
}

/// Prepare the board: only the UART needs starting.
pub fn init() {
    uart::init();
}

pub use super::psci::{power_off, reset};
