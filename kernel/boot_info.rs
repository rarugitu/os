//! boot_info.rs — reading the record the EFI loader left for us (PRD 0009 PAR-3)
//!
//! cpu/boot.rs passes on whatever was in register x0 when the kernel started.
//! Started through the EFI loader (Parallels, or QEMU with UEFI firmware),
//! that's the address of a boot info record (efi/boot_info.rs). Started any
//! other way, it's something else: a device tree's address, or 0.
//!
//! So we trust x0 only if it's exactly the page below the kernel, and the
//! record there has the right magic and version. Then we copy the record into
//! the kernel's own memory: once the MMU is on, that page isn't mapped.
//!
//! Read next: drivers/framebuffer.rs, which takes the screen from the record.

// The record's layout, shared with the EFI loader.
#[path = "../efi/boot_info.rs"]
mod record;
pub use record::{BootInfo, PIXELS_BGRX, PIXELS_RGBX};

use crate::cpu::mmu;
use crate::lib::global::Global;

/// Our copy, if the loader left one.
static RECORD: Global<Option<BootInfo>> = Global::new(None);

/// Check and copy the record at `address`. Before the MMU is on.
pub fn read(address: u64) {
    let expected = mmu::kernel_start() - record::BELOW_KERNEL;
    if address != expected {
        return; // not started by our loader: don't even look
    }
    // SAFETY: the loader put a record on this page (and if something else
    // did, the checks below throw it away). It's ordinary RAM, so reading it
    // can't fault.
    let found = unsafe { core::ptr::read_volatile(address as *const BootInfo) };
    if found.magic != record::MAGIC || found.version != record::VERSION {
        return;
    }
    RECORD.set(Some(found));
}

/// Our copy of the record, or None if the kernel wasn't started by the EFI loader.
pub fn get() -> Option<BootInfo> {
    RECORD.get()
}
