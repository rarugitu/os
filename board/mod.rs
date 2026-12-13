//! board/mod.rs — the interface between Heniek and the machine it runs on
//!
//! QEMU's "virt" machine and a Raspberry Pi 4 have the same kind of CPU but
//! different "boards": the UART sits at a different address, RAM starts
//! somewhere else, and rebooting works differently. Everything that differs
//! lives in board/ and is reached only through this module, so the rest of the
//! kernel never needs a `#[cfg]` for a specific machine (PRD 0000, principle 3).
//!
//! Each board is one file, board/<name>.rs, with the same items:
//!
//! ```text
//! NAME, UART_BASE, UART_CLOCK, DEVICE_BASE/SIZE, RAM_BASE/SIZE,
//! UNMAPPED_ADDRESS, SCREEN, GICD_BASE/GICC_BASE/GICR_BASE,
//! PCIE_ECAM/PCIE_WINDOW/PCIE_CPU_OFFSET
//! init()       prepare the board's devices; afterwards the UART can be used
//! power_off()  switch the machine off (on QEMU this ends the QEMU process)
//! reset()      restart the machine from scratch
//! ```
//!
//! The Makefile picks the board with BOARD=<name> (default qemu-virt) and
//! passes it to the compiler as `--cfg board="<name>"`; the `#[cfg]` lines below
//! choose that board's file and make its items appear as `board::NAME`,
//! `board::init()`, and so on. Something a board doesn't have is an `Option`
//! set to `None` (the Pi has no GICv3 redistributors), never a missing item.
//!
//! Only board files may contain raw hardware addresses (PRD 0006 COM-4).
//!
//! Read next: board/qemu_virt.rs.

#[cfg(board = "qemu-virt")]
#[path = "qemu_virt.rs"]
mod chosen;

#[cfg(board = "rpi4")]
#[path = "rpi4.rs"]
mod chosen;

#[cfg(board = "parallels")]
#[path = "parallels.rs"]
mod chosen;

pub use chosen::*;

// Power off and reboot through firmware calls: QEMU virt and Parallels.
#[cfg(any(board = "qemu-virt", board = "parallels"))]
mod psci;

// The Pi 4's PCI Express, which the kernel starts itself (PRD 0010).
#[cfg(board = "rpi4")]
pub mod rpi4_pcie;

/// Where the screen's framebuffer comes from (PRD 0009, drivers/framebuffer.rs).
#[derive(Clone, Copy, PartialEq)]
pub enum ScreenSource {
    /// The EFI loader asked UEFI and wrote it in the boot info record.
    BootInfo,
    /// The Pi's GPU firmware, asked through the mailbox.
    Mailbox,
}
