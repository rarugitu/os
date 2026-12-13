//! boot_info.rs — what the EFI loader tells the kernel (PRD 0009 PAR-2, PAR-3)
//!
//! Once the loader has called ExitBootServices, the UEFI firmware is gone, and
//! the kernel can't ask it anything. So the loader writes down what it found
//! out (where the screen's framebuffer is, where PCIe's configuration space
//! is, where the interrupt controller is) in a small record, and passes the
//! record's address to the kernel in x0.
//!
//! Where the record lives: on the 4 KiB page just below the kernel
//! (KERNEL_BASE - BELOW_KERNEL), which the loader claims together with the
//! kernel's memory. The kernel believes x0 only if it holds exactly that
//! address AND the record starts with the magic "HENIEKBI" and has our version.
//! On a Raspberry Pi, or QEMU with `make run`, x0 holds something else (the
//! device tree's address, or 0), so those boards are unaffected.
//!
//! This file is shared: efi/loader.rs fills the record in, and
//! kernel/boot_info.rs reads it. Both are separate programs, so `repr(C)`
//! fixes the layout: both sides see the same bytes in the same places.

/// The record's first 8 bytes (no terminating zero stored).
pub const MAGIC: [u8; 8] = *b"HENIEKBI";
/// Bump when the layout below changes (2: the GIC).
pub const VERSION: u32 = 2;
/// The record's page: just below the kernel.
pub const BELOW_KERNEL: u64 = 4096;

// How a framebuffer pixel is laid out in memory, as 4 bytes.
pub const PIXELS_NONE: u32 = 0; // no framebuffer: the kernel stays serial-only
pub const PIXELS_RGBX: u32 = 1; // byte 0 red, byte 1 green, byte 2 blue, byte 3 unused
pub const PIXELS_BGRX: u32 = 2; // byte 0 blue, byte 1 green, byte 2 red, byte 3 unused

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BootInfo {
    pub magic: [u8; 8],         // "HENIEKBI"
    pub version: u32,           // VERSION
    pub pixel_format: u32,      // PIXELS_...
    pub framebuffer: u64,       // address of the top-left pixel
    pub framebuffer_size: u64,  // in bytes
    pub width: u32,             // visible pixels per line
    pub height: u32,            // visible lines
    pub pixels_per_line: u32,   // pixels from one line to the next (>= width)
    pub pcie_first_bus: u32,    // PCIe buses covered by the ECAM area (for 0010)
    pub pcie_ecam: u64,         // PCIe configuration space (ECAM), or 0 if none
    pub pcie_last_bus: u32,
    pub gic_version: u32, // from ACPI's MADT (PRD 0011 GIC-3): 2, 3, or 0 if not said
    pub gicd: u64,        // the GIC's distributor, or 0 if no MADT
    pub gicc: u64,        // GICv2's CPU interface
    pub gicr: u64,        // GICv3's redistributors
}
