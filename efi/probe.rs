//! probe.rs — a debug report of what the firmware and the machine offer
//!
//! Built only with `make ... LOADER_DEBUG=1` (the Makefile then passes
//! `--cfg loader_debug`, and efi/loader.rs includes this file). Before the
//! loader does anything else, it prints what Heniek's screen and USB drivers
//! will need to know about this machine (PRDs 0009 and 0010):
//!
//!   1. the ACPI tables the firmware published (MCFG, DBG2, ...),
//!   2. the screen modes of the Graphics Output Protocol (GOP), the current
//!      one, and where its framebuffer is,
//!   3. every PCI device, found through the ACPI MCFG table, with its class
//!      ("USB controller", "display", ...) and first memory window (BAR),
//!   4. for each USB 3 (xHCI) controller: its ports, and the speed of every
//!      device plugged in, read from the port status registers.
//!
//! It only reads: it never changes a mode, a device or a register. Nothing
//! here is in normal builds, so it doesn't count towards the loader's size.
//!
//! Read next: efi/loader.rs, which calls probe_machine().
//! References: ACPI 6.5 (MCFG: PCI Firmware Spec 3.3, section 4.1.2), UEFI 2.10
//! section 12.9 (GOP), PCI Express Base Spec (configuration space), xHCI 1.2
//! sections 5.3 (capability registers) and 5.4.8 (PORTSC).

use crate::efi::{self, SUCCESS};
use crate::{
    ACPI_HEADER_SIZE, ACPI_LENGTH, MCFG_END_BUS, MCFG_ENTRY_SIZE, MCFG_FIRST_ENTRY, MCFG_START_BUS,
};
use crate::{Acpi, Dec, Hex, Show, find_acpi_table, find_gop, find_xsdt, number};

// ECAM ("enhanced configuration access"): each PCI function's 4 KiB of
// configuration registers sit at base + (bus << 20 | device << 15 | function << 12).
const ECAM_BUS_SHIFT: u64 = 20;
const ECAM_DEVICE_SHIFT: u64 = 15;
const ECAM_FUNCTION_SHIFT: u64 = 12;
const PCI_DEVICES: u64 = 32;
const PCI_FUNCTIONS: u64 = 8;
const PCI_VENDOR_ID: u64 = 0x00; // 0xffff: nothing here
const PCI_DEVICE_ID: u64 = 0x02;
const PCI_CLASS: u64 = 0x08; // revision (8 bits), then class code (24 bits)
const PCI_HEADER_TYPE: u64 = 0x0e; // bit 7: the device has more than one function
const PCI_BAR0: u64 = 0x10;
const PCI_NO_DEVICE: u16 = 0xffff;
const PCI_MULTI_FUNCTION: u8 = 0x80;
const PCI_BAR_64BIT: u32 = 0x04; // BAR type bits: a 64-bit address in two BARs
const PCI_BAR_TYPE_MASK: u32 = 0x06;
const PCI_BAR_FLAGS_MASK: u64 = 0x0f;
const PCI_CLASS_XHCI: u32 = 0x0c_0330; // serial bus / USB / xHCI
const PROBE_MAX_BUSES: u32 = 16; // enough for a VM; keeps the scan quick

// xHCI registers (xHCI 1.2, sections 5.3 and 5.4).
const XHCI_CAPLENGTH: u64 = 0x00; // byte: where the operational registers start
const XHCI_HCSPARAMS1: u64 = 0x04; // bits 31..24: number of ports
const XHCI_HCCPARAMS1: u64 = 0x10; // bits 31..16: first extended capability (in dwords)
const XHCI_PORTS_SHIFT: u32 = 24;
const XHCI_XECP_SHIFT: u32 = 16;
const XHCI_PORTSC_BASE: u64 = 0x400; // operational: the first port's status register
const XHCI_PORT_STRIDE: u64 = 0x10;
const PORTSC_CONNECTED: u32 = 1 << 0;
const PORTSC_SPEED_SHIFT: u32 = 10;
const PORTSC_SPEED_MASK: u32 = 0xf;
const XHCI_CAP_ID_LEGACY: u32 = 1; // extended capability: "USB legacy support"
const XHCI_LEGACY_BIOS: u32 = 1 << 16; // the firmware owns the controller
const XHCI_LEGACY_OS: u32 = 1 << 24; // the OS owns it
const BYTE_MASK: u32 = 0xff;

/// A number in hexadecimal with at least this many digits ("%02x" in C).
struct Padded(u64, u32);

impl Show for Padded {
    fn show(self) {
        number(self.0, 16, self.1);
    }
}

/// Device registers must be read with one access of the right size, never
/// byte by byte: `read_volatile` does exactly one read of type T.
fn mmio<T>(address: u64) -> T {
    // SAFETY: only used on ECAM and BAR addresses the firmware gave us; the
    // firmware maps them 1:1.
    unsafe { core::ptr::read_volatile(address as *const T) }
}

/// A USB speed number from a port's status register, as text.
fn speed_name(speed: u32) -> &'static str {
    match speed {
        1 => "full (12 Mb/s)",
        2 => "low (1.5 Mb/s)",
        3 => "high (480 Mb/s)",
        4 => "super (5 Gb/s)",
        5 => "super+ (10 Gb/s)",
        _ => "unknown",
    }
}

fn pixel_format_name(format: u32) -> &'static str {
    match format {
        efi::PIXEL_RGBX => "RGBX",
        efi::PIXEL_BGRX => "BGRX",
        efi::PIXEL_BIT_MASK => "bit masks",
        _ => "no framebuffer (BLT only)",
    }
}

fn pci_class_name(class_code: u32) -> &'static str {
    match class_code >> 16 {
        // the base class: the top byte
        0x01 => "storage",
        0x02 => "network",
        0x03 => "display",
        0x04 => "multimedia",
        0x06 => "bridge",
        0x09 => "input",
        0x0c if class_code == PCI_CLASS_XHCI => "USB 3 controller (xHCI)",
        0x0c => "serial bus",
        _ => "other",
    }
}

/// 1. The ACPI tables: just their 4-letter signatures.
fn probe_acpi() {
    let Some(xsdt) = find_xsdt() else {
        print!("ACPI: no tables\n");
        return;
    };
    print!("ACPI tables:");
    let length = xsdt.u32(ACPI_LENGTH) as usize;
    let mut offset = ACPI_HEADER_SIZE;
    while offset + 8 <= length {
        let signature = Acpi(xsdt.u64(offset) as *const u8).u32(0).to_le_bytes();
        print!(" ", &signature[..]);
        offset += 8;
    }
    print!("\n");
}

/// 2. The screen, as the firmware's Graphics Output Protocol describes it.
fn probe_screen() {
    let gop = match find_gop() {
        Ok(gop) => gop,
        Err(status) => return print!("Screen: no GOP (status ", Hex(status), ")\n"),
    };
    // SAFETY: the firmware's GOP and its mode descriptions, while boot services run.
    unsafe {
        let mode = &*(*gop).current;
        let info = &*mode.info;
        print!("Screen: mode ", Dec(mode.mode), " of ", Dec(mode.max_mode), ": ");
        print!(Dec(info.width), "x", Dec(info.height), ", ", pixel_format_name(info.pixel_format));
        print!(", ", Dec(info.pixels_per_line), " pixels per line\n");
        print!("  framebuffer at ", Hex(mode.framebuffer_base), ", ");
        print!(Dec(mode.framebuffer_size), " bytes\n");
        for number in 0..mode.max_mode {
            let mut size = 0;
            let mut info = core::ptr::null();
            if ((*gop).query_mode)(gop, number, &mut size, &mut info) == SUCCESS {
                let info = &*info;
                print!("  mode ", Dec(number), ": ", Dec(info.width), "x", Dec(info.height), " ");
                print!(pixel_format_name(info.pixel_format), "\n");
            }
        }
    }
}

/// 4. An xHCI controller's ports, and what's plugged into them.
fn probe_xhci(base: u64) {
    let caplength = u64::from(mmio::<u8>(base + XHCI_CAPLENGTH));
    let ports = mmio::<u32>(base + XHCI_HCSPARAMS1) >> XHCI_PORTS_SHIFT;
    let mut xecp = mmio::<u32>(base + XHCI_HCCPARAMS1) >> XHCI_XECP_SHIFT;
    print!("    xHCI: ", Dec(ports), " ports\n");
    for port in 0..ports {
        let status: u32 =
            mmio(base + caplength + XHCI_PORTSC_BASE + u64::from(port) * XHCI_PORT_STRIDE);
        if status & PORTSC_CONNECTED != 0 {
            let speed = (status >> PORTSC_SPEED_SHIFT) & PORTSC_SPEED_MASK;
            print!("    port ", Dec(port + 1), ": a device, ", speed_name(speed));
            print!(" speed (PORTSC ", Hex(status), ")\n");
        }
    }
    // The "USB legacy support" capability says who owns the controller now.
    while xecp != 0 {
        let value: u32 = mmio(base + u64::from(xecp) * 4);
        if value & BYTE_MASK == XHCI_CAP_ID_LEGACY {
            let yes_no = |bit| if value & bit != 0 { "yes" } else { "no" };
            print!("    owner: firmware ", yes_no(XHCI_LEGACY_BIOS));
            print!(", OS ", yes_no(XHCI_LEGACY_OS), "\n");
        }
        let next = (value >> 8) & BYTE_MASK;
        xecp = if next != 0 { xecp + next } else { 0 };
    }
}

/// The address in a device's first memory window (BAR0), without its flag bits.
fn pci_bar0(config: u64) -> u64 {
    let low: u32 = mmio(config + PCI_BAR0);
    let mut address = u64::from(low) & !PCI_BAR_FLAGS_MASK;
    if low & PCI_BAR_TYPE_MASK == PCI_BAR_64BIT {
        address |= u64::from(mmio::<u32>(config + PCI_BAR0 + 4)) << 32;
    }
    address
}

/// One PCI function, if it's there. Returns false if there's nothing at
/// function 0, or if it's a single-function device: no point looking further.
fn probe_function(ecam: u64, bus: u32, device: u64, function: u64) -> bool {
    let config = ecam
        + (u64::from(bus) << ECAM_BUS_SHIFT)
        + (device << ECAM_DEVICE_SHIFT)
        + (function << ECAM_FUNCTION_SHIFT);
    let vendor: u16 = mmio(config + PCI_VENDOR_ID);
    if vendor == PCI_NO_DEVICE {
        return function != 0; // no function 0: no device at all
    }
    let class_code = mmio::<u32>(config + PCI_CLASS) >> 8;
    let bar0 = pci_bar0(config);
    print!("  ", Padded(bus.into(), 2), ":", Padded(device, 2), ".", Dec(function), " ");
    print!(Padded(vendor.into(), 4), ":", Padded(mmio::<u16>(config + PCI_DEVICE_ID).into(), 4));
    print!(" class ", Padded(class_code.into(), 6), " ", pci_class_name(class_code));
    print!(", BAR0 ", Hex(bar0), "\n");
    if class_code == PCI_CLASS_XHCI && bar0 != 0 {
        probe_xhci(bar0);
    }
    function != 0 || mmio::<u8>(config + PCI_HEADER_TYPE) & PCI_MULTI_FUNCTION != 0
}

/// 3. Every PCI function on the first few buses of each segment.
fn probe_pci() {
    let Some(mcfg) = find_acpi_table(b"MCFG") else {
        print!("PCI: no MCFG table\n");
        return;
    };
    let length = mcfg.u32(ACPI_LENGTH) as usize;
    let mut entry = MCFG_FIRST_ENTRY;
    while entry + MCFG_ENTRY_SIZE <= length {
        let ecam = mcfg.u64(entry);
        let first = u32::from(mcfg.u8(entry + MCFG_START_BUS));
        let last = u32::from(mcfg.u8(entry + MCFG_END_BUS));
        print!("PCI: ECAM at ", Hex(ecam), ", buses ", Dec(first), "-", Dec(last), "\n");
        for bus in first..=last.min(first + PROBE_MAX_BUSES - 1) {
            for device in 0..PCI_DEVICES {
                for function in 0..PCI_FUNCTIONS {
                    if !probe_function(ecam, bus, device, function) {
                        break;
                    }
                }
            }
        }
        entry += MCFG_ENTRY_SIZE;
    }
}

pub fn probe_machine() {
    print!("---- Heniek loader probe (LOADER_DEBUG) ----\n");
    probe_acpi();
    probe_screen();
    probe_pci();
    print!("---- end of probe ----\n");
}
