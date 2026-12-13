//! pci.rs — finding a device on PCI Express (PRD 0010 PCI-1, PCI-4, PCI-5)
//!
//! PCI Express is a bus that devices plug into: on a PC, graphics cards and
//! USB controllers; in a VM, the virtual ones. Every device ("function") has
//! 4 KiB of configuration space that says who it is and how to reach it:
//!
//! ```text
//! offset 0x00  vendor ID, device ID     who made it (0xffff: nothing here)
//! offset 0x04  command                  switch on memory access, DMA
//! offset 0x08  class code               what it is: 0x0c0330 = USB 3 (xHCI)
//! offset 0x0e  header type              bit 7: more functions in this device
//! offset 0x10  BAR0                     where its registers appear in memory
//! ```
//!
//! With ECAM ("enhanced configuration access"), all of that is plain memory:
//! function f of device d on bus b sits at ecam + (b << 20 | d << 15 | f << 12).
//! Where ECAM is comes from the boot info record (the firmware's ACPI MCFG
//! table, read by the EFI loader), or from the board file (QEMU virt). The
//! Pi 4 has no ECAM: board/rpi4_pcie.rs starts its PCIe first, and shows us
//! one function's configuration space at a time (`rpi4_pcie::config`).
//!
//! A BAR ("base address register") holds the address of the device's
//! registers. UEFI firmware has already chosen one: we keep it. Started
//! without firmware (QEMU's `make run`), it's 0, and we put the registers at
//! the start of the board's PCI memory window. (On the Pi, the CPU sees that
//! window at another address: board::PCIE_CPU_OFFSET higher.)
//!
//! This runs once at boot, before the MMU is on: configuration space isn't
//! in the page tables, and doesn't need to be.
//!
//! Read next: drivers/xhci.rs, the USB controller we're looking for.
//! Reference: PCI Express Base Specification, chapter 7 (configuration space).

use crate::board;

/// Serial bus controller / USB / xHCI.
pub const CLASS_XHCI: u32 = 0x0c_0330;

const ECAM_BUS_SHIFT: u64 = 20;
const ECAM_DEVICE_SHIFT: u64 = 15;
const ECAM_FUNCTION_SHIFT: u64 = 12;
const DEVICES_PER_BUS: u32 = 32;
const FUNCTIONS: u32 = 8;
const MAX_BUSES: u32 = 16; // plenty for a VM; keeps the scan short

const PCI_VENDOR_ID: u64 = 0x00;
const PCI_DEVICE_ID: u64 = 0x02;
const PCI_COMMAND: u64 = 0x04;
const PCI_CLASS_REVISION: u64 = 0x08; // class code in bits 31:8, revision in 7:0
const PCI_HEADER_TYPE: u64 = 0x0e;
const PCI_BAR0: u64 = 0x10;
const NO_DEVICE: u16 = 0xffff;
const MULTI_FUNCTION: u8 = 0x80;
const COMMAND_MEMORY: u16 = 1 << 1; // respond to accesses to its BARs
const COMMAND_BUS_MASTER: u16 = 1 << 2; // allowed to read and write RAM itself (DMA)
const BAR_64BIT: u32 = 0x4; // the BAR's address continues in the next BAR
const BAR_TYPE_MASK: u32 = 0x6;
const BAR_FLAGS_MASK: u32 = 0xf;

/// A device we found: where it is (printed as bb:dd.f), who made it, which
/// model, and where the CPU finds its registers.
#[derive(Clone, Copy)]
pub struct Device {
    pub bus: u32,
    pub device: u32,
    pub function: u32,
    pub vendor_id: u16,
    pub device_id: u16,
    pub bar0: u64,
}

/// Configuration space is read and written with accesses of exactly the
/// field's size: `T` is u8, u16 or u32.
fn read<T>(address: u64) -> T {
    // SAFETY: only called with addresses inside configuration space, which
    // find_ecam/config_space found; before the MMU is on, nothing else is needed.
    unsafe { core::ptr::read_volatile(address as *const T) }
}

fn write<T>(address: u64, value: T) {
    // SAFETY: as for read.
    unsafe { core::ptr::write_volatile(address as *mut T, value) }
}

/// Where configuration space is (ECAM, first bus, last bus): from the boot
/// info record, else the board. Err says why there's none we can reach
/// (None: this machine simply has no PCIe).
#[cfg(not(board = "rpi4"))]
fn find_ecam() -> Result<(u64, u32, u32), Option<&'static str>> {
    match crate::boot_info::get() {
        Some(info) if info.pcie_ecam != 0 => {
            Ok((info.pcie_ecam, info.pcie_first_bus, info.pcie_last_bus))
        }
        _ => board::PCIE_ECAM.map(|ecam| (ecam, 0, 0)).ok_or(None),
    }
}

/// On the Pi: start PCIe, then buses 0 and 1, the controller and the VL805.
#[cfg(board = "rpi4")]
fn find_ecam() -> Result<(u64, u32, u32), Option<&'static str>> {
    board::rpi4_pcie::start().map_err(Some)?;
    Ok((0, 0, 1))
}

/// Where a function's configuration space is (None: there's no such place).
#[cfg(not(board = "rpi4"))]
fn config_space(ecam: u64, bus: u32, device: u32, function: u32) -> Option<u64> {
    Some(ecam + ((bus as u64) << ECAM_BUS_SHIFT) + ((device as u64) << ECAM_DEVICE_SHIFT)
        + ((function as u64) << ECAM_FUNCTION_SHIFT))
}

#[cfg(board = "rpi4")]
fn config_space(_ecam: u64, bus: u32, device: u32, function: u32) -> Option<u64> {
    board::rpi4_pcie::config(bus, device, function)
}

/// Make sure BAR0 has an address (PCI-5), and return where the CPU finds
/// it; None if it can't have one.
fn set_up_bar0(config: u64) -> Option<u64> {
    let low: u32 = read(config + PCI_BAR0);
    let is_64bit = low & BAR_TYPE_MASK == BAR_64BIT;
    let mut address = (low & !BAR_FLAGS_MASK) as u64;
    if is_64bit {
        address |= (read::<u32>(config + PCI_BAR0 + 4) as u64) << 32;
    }
    if address == 0 {
        // Nobody chose one: the start of the board's window, if it has one.
        address = board::PCIE_WINDOW?;
        write(config + PCI_BAR0, address as u32);
        if is_64bit {
            write(config + PCI_BAR0 + 4, (address >> 32) as u32);
        }
    }
    // Switch on memory access and DMA. (A 16-bit field, written as such.)
    let command: u16 = read(config + PCI_COMMAND);
    write(config + PCI_COMMAND, command | COMMAND_MEMORY | COMMAND_BUS_MASTER);
    Some(address + board::PCIE_CPU_OFFSET)
}

/// Find the first device of this class. Err says why there's none: a
/// reason, or None if this board has no PCIe at all.
pub fn find(class_code: u32) -> Result<Device, Option<&'static str>> {
    let (ecam, first, last) = find_ecam()?;
    for bus in first..=last.min(first + MAX_BUSES - 1) {
        for device in 0..DEVICES_PER_BUS {
            for function in 0..FUNCTIONS {
                let present = |&config: &u64| read::<u16>(config + PCI_VENDOR_ID) != NO_DEVICE;
                let Some(config) = config_space(ecam, bus, device, function).filter(present) else {
                    break; // no function here, so no more in this device either
                };
                if read::<u32>(config + PCI_CLASS_REVISION) >> 8 == class_code {
                    let (vendor_id, device_id) =
                        (read(config + PCI_VENDOR_ID), read(config + PCI_DEVICE_ID));
                    let bar0 = set_up_bar0(config).ok_or(Some("its registers have no address"))?;
                    return Ok(Device { bus, device, function, vendor_id, device_id, bar0 });
                }
                if function == 0 && read::<u8>(config + PCI_HEADER_TYPE) & MULTI_FUNCTION == 0 {
                    break; // a single-function device
                }
            }
        }
    }
    Err(Some("none on the PCI bus"))
}
