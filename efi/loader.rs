//! loader.rs — the EFI loader: from UEFI firmware to Heniek's kernel
//!
//! On QEMU and the Raspberry Pi, something simply copies the kernel to its
//! address and jumps to it. A Parallels VM works like a modern PC instead:
//! its UEFI firmware runs an "EFI application" from a disk, and keeps
//! control of the machine (memory, screen, devices) until the application
//! says it's done. This program is that application. Its job, in order:
//!
//!   1. find the screen (the firmware's Graphics Output Protocol, GOP) and
//!      say hello on the firmware's console (the VM window),
//!   2. check that the UART is where board/<board>.rs says (ACPI DBG2 table),
//!   3. ask the firmware for exactly the memory the kernel needs,
//!   4. copy the kernel there (it's inside this program: see KERNEL below),
//!      and write down what the kernel needs to know (the screen, PCIe, the
//!      interrupt controller) in a boot info record just below it
//!      (efi/boot_info.rs),
//!   5. tell the firmware to step aside (ExitBootServices),
//!   6. switch the MMU and caches off and jump (efi/handoff.rs).
//!
//! After step 5 the firmware is gone: no more printing on the VM window,
//! no more memory allocation. That's why everything that can fail happens
//! before it, with a clear message.
//!
//! This file is the crate root: the Makefile runs `rustc --target
//! aarch64-unknown-uefi ... efi/loader.rs`, and the compiler (with its linker,
//! lld-link) writes a complete PE/COFF file, the format UEFI runs, starting at
//! `efi_main` below. `#![no_std]` and `#![no_main]` as in kernel/main.rs.
//!
//! The loader must stay small (6 KiB without the kernel it carries, PRD 0008
//! D8). So it doesn't use Rust's `core::fmt` formatting, which alone would
//! take that much: `print!` below only knows text and two kinds of numbers.
//!
//! Built with LOADER_DEBUG=1, it also runs efi/probe.rs first, which lists
//! what the firmware and the machine offer (ACPI tables, screen modes, PCI
//! and USB devices), on the VM window and on the serial port.
//!
//! Read next: efi/efi.rs (the UEFI structures), efi/handoff.rs, then
//!            cpu/boot.rs, where the kernel starts.
//! Reference: UEFI Specification 2.10, sections 7.2 (memory) and 7.4
//!            (ExitBootServices); ACPI 6.5, chapter 5.2 (the tables).

#![no_std]
#![no_main]
// The board file below is the kernel's: most of it (and of the stand-ins that
// let it compile here) is unused by the loader, which is fine.
#![allow(dead_code)]

/// `print!("text", Hex(number), Dec(number), ...)`: each part in turn, on the
/// firmware console. Defined first, so efi/probe.rs can use it too.
macro_rules! print {
    ($($part:expr),* $(,)?) => {{ $( $crate::Show::show($part); )* }};
}

mod boot_info;
mod efi;
#[path = "../lib/global.rs"]
mod global;
mod handoff;
#[cfg(loader_debug)]
mod probe;

// The board's facts (UART_BASE, LOADER_ECHO_SERIAL), from the same file the
// kernel uses. That file also holds the board's functions, which use parts of
// the kernel: the four stand-ins after it let it compile here. They're never
// called, so none of them end up in BOOTAA64.EFI.
#[cfg_attr(board = "qemu-virt", path = "../board/qemu_virt.rs")]
#[cfg_attr(board = "parallels", path = "../board/parallels.rs")]
#[allow(unused_imports)]
mod board;
#[cfg(board = "rpi4")]
compile_error!("the EFI loader is for boards started by UEFI: qemu-virt, parallels");
enum ScreenSource { BootInfo, Mailbox }
mod psci { pub fn power_off() {} pub fn reset() {} }
mod drivers { pub mod uart { pub fn init() {} } }
fn boot_el() -> u32 { 0 }

use boot_info::BootInfo;
use core::ptr::{null, null_mut};
use efi::{ALLOCATE_ADDRESS, LOADER_DATA, SUCCESS};
use efi::{Gop, GopModeInfo, Guid, Handle, Status, SystemTable};
use global::Global;

/// The kernel's and the shell's addresses, passed in by the Makefile as text
/// ("0x40080000") and turned into numbers while compiling.
const fn address(text: &str) -> u64 {
    match u64::from_str_radix(text.split_at(2).1, 16) {
        Ok(value) => value,
        Err(_) => panic!("not a hexadecimal address"),
    }
}
const KERNEL_BASE: u64 = address(env!("HENIEK_KERNEL_BASE"));
const USER_BASE: u64 = address(env!("HENIEK_USER_BASE"));

// The memory we claim starts one page lower, with the boot info record.
const USER_MEMORY_SIZE: u64 = 2 * 1024 * 1024;
const BOOT_INFO_ADDRESS: u64 = KERNEL_BASE - boot_info::BELOW_KERNEL;
const MEMORY_START: u64 = BOOT_INFO_ADDRESS;
const MEMORY_END: u64 = USER_BASE + USER_MEMORY_SIZE;

/// The kernel: the flat binary kernel.bin, copied into this program while
/// compiling (the Makefile names the file in HENIEK_KERNEL_IMAGE). So
/// BOOTAA64.EFI contains kernel.bin, which contains user.bin, like a set of
/// Russian dolls.
static KERNEL: &[u8] = include_bytes!(env!("HENIEK_KERNEL_IMAGE"));

/// The largest screen mode we switch to (PAR-1): the kernel's text grid
/// covers up to 1920x1080 (drivers/screen.rs).
const LARGEST_WIDTH: u32 = 1920;
const LARGEST_HEIGHT: u32 = 1080;

/// GOP's GUID, as bytes in memory (9042a9de-23dc-4a38-96fb-7aded080516a).
const GOP_GUID: Guid = [
    0xde, 0xa9, 0x42, 0x90, 0xdc, 0x23, 0x38, 0x4a, 0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a,
];

// ---- ACPI's layout: where things are inside the tables --------------------

/// The GUID under which UEFI publishes the ACPI 2.0+ tables, as bytes in
/// memory (8868e871-e4f1-11d3-bc22-0080c73c8881).
const ACPI_20_GUID: Guid = [
    0x71, 0xe8, 0x68, 0x88, 0xf1, 0xe4, 0xd3, 0x11, 0xbc, 0x22, 0x00, 0x80, 0xc7, 0x3c, 0x88, 0x81,
];
const RSDP_XSDT_ADDRESS: usize = 24; // RSDP: where the 64-bit table list (XSDT) is
const ACPI_HEADER_SIZE: usize = 36; // every ACPI table starts with 36 bytes of header
const ACPI_LENGTH: usize = 4; // header: the table's length in bytes, signature included

const DBG2_DEVICE_OFFSET: usize = 36; // DBG2: offset of the first debug-device entry
const DBG2_DEVICE_COUNT: usize = 40; // DBG2: number of entries
const DEVICE_LENGTH: usize = 1; // entry: its own length
const DEVICE_PORT_TYPE: usize = 12; // entry: what kind of port
const DEVICE_ADDRESS_OFFSET: usize = 18; // entry: where its address structure is
const ADDRESS_FIELD: usize = 4; // address structure: where the 64-bit address is
const PORT_TYPE_SERIAL: u16 = 0x8000;

// MCFG, where PCIe's configuration space is: after the header, 8 reserved
// bytes, then one 16-byte entry per PCI segment: ECAM base address (8 bytes),
// segment (2), first bus (1), last bus (1).
const MCFG_FIRST_ENTRY: usize = 44;
const MCFG_ENTRY_SIZE: usize = 16;
const MCFG_START_BUS: usize = 10;
const MCFG_END_BUS: usize = 11;

// MADT ("APIC"), the interrupt controller: after the header and 8 bytes,
// entries of (type, length, ...). The three about the GIC, and where their
// addresses are inside them (ACPI 6.5, 5.2.12.14-17).
const MADT_FIRST_ENTRY: usize = 44;
const MADT_GICC: u8 = 0x0b; // one per core: its CPU interface
const MADT_GICD: u8 = 0x0c; // the distributor, and the GIC's version
const MADT_GICR: u8 = 0x0e; // a range of GICv3 redistributors
const GICC_BASE: usize = 32;
const GICC_GICR_BASE: usize = 60; // GICv3, if there are no MADT_GICR entries
const GICD_BASE: usize = 8;
const GICD_VERSION: usize = 20;
const GICR_BASE: usize = 4;

/// How many times we try ExitBootServices (see step 5).
const EXIT_ATTEMPTS: u32 = 3;
const MEMORY_MAP_BYTES: usize = 32 * 1024;

/// Set by efi_main(): the firmware's system table, the loader's starting
/// point. (lib/global.rs explains Global: one core, no interrupts.)
static SYSTEM_TABLE: Global<*const SystemTable> = Global::new(null());
/// The memory map's buffer, in 8-byte words because its entries hold 8-byte numbers.
static MEMORY_MAP: Global<[u64; MEMORY_MAP_BYTES / 8]> = Global::new([0; MEMORY_MAP_BYTES / 8]);

fn system() -> &'static SystemTable {
    // SAFETY: efi_main stored the firmware's table first thing, and the
    // firmware keeps it until ExitBootServices (after which we don't print).
    unsafe { &*SYSTEM_TABLE.get() }
}

fn boot_services() -> &'static efi::BootServices {
    // SAFETY: as in system(): the firmware's own table.
    unsafe { &*system().boot_services }
}

// ---- Printing on the firmware console --------------------------------------

/// Something `print!` can show.
trait Show {
    fn show(self);
}

impl Show for &str {
    fn show(self) {
        out(self.as_bytes());
    }
}

impl Show for &[u8] {
    fn show(self) {
        out(self);
    }
}

/// A number in hexadecimal, without "0x" (the C version printed "%lx").
struct Hex<T>(T);
/// A number in decimal.
struct Dec<T>(T);

impl<T: Into<u64>> Show for Hex<T> {
    fn show(self) {
        number(self.0.into(), 16, 1);
    }
}

impl<T: Into<u64>> Show for Dec<T> {
    fn show(self) {
        number(self.0.into(), 10, 1);
    }
}

/// Print `value` in `base` (10 or 16), with at least `digits` digits. The
/// digits before the last one are printed first, by calling ourselves.
fn number(value: u64, base: u64, digits: u32) {
    if value >= base || digits > 1 {
        number(value / base, base, digits.saturating_sub(1));
    }
    // (`& 15` changes nothing, since the digit is below 16, but it lets the
    // compiler see that, so it leaves out the "index too big" check.)
    out(&[b"0123456789abcdef"[(value % base) as usize & 15]]);
}

/// UEFI wants UTF-16 text with "\r\n" line endings. Each byte (all our text
/// is ASCII) becomes one 16-bit character in a small buffer, which goes to
/// the firmware when full and at the end.
fn out(text: &[u8]) {
    let mut buffer = [0u16; 64];
    let mut length = 0;
    for &c in text {
        if c == b'\n' {
            serial_echo(b'\r');
            buffer[length] = u16::from(b'\r');
            length += 1;
        }
        serial_echo(c);
        buffer[length] = u16::from(c);
        length += 1;
        if length >= buffer.len() - 2 {
            flush(&mut buffer, length);
            length = 0;
        }
    }
    flush(&mut buffer, length);
}

fn flush(buffer: &mut [u16; 64], length: usize) {
    // UEFI strings end with a 0. (`% 64` changes nothing, as length is at most
    // 62, but like `& 15` in number() it spares a check.)
    buffer[length % 64] = 0;
    let console = system().console_out;
    // SAFETY: the firmware's console, and a 0-terminated string.
    unsafe { ((*console).output_string)(console, buffer.as_ptr()) };
}

// Debug builds can also echo everything they print to the serial port, so
// the probe's report can be copied from `make parallels`. Only on boards that
// ask for it (where the firmware console is a screen, not the serial port),
// and only once the firmware's DBG2 table has confirmed the UART's address:
// writing to a wrong address could hit some other device.
#[cfg(loader_debug)]
static ECHO_TO_SERIAL: Global<bool> = Global::new(false);
#[cfg(loader_debug)]
const PL011_DATA: u64 = 0x00; // PL011 register: send a character
#[cfg(loader_debug)]
const PL011_FLAGS: u64 = 0x18; // PL011 register: status flags
#[cfg(loader_debug)]
const PL011_FLAGS_TXFF: u32 = 1 << 5; // "transmit buffer full"

fn serial_echo(c: u8) {
    #[cfg(loader_debug)]
    if board::LOADER_ECHO_SERIAL && ECHO_TO_SERIAL.get() {
        let uart = board::UART_BASE;
        // SAFETY: DBG2 confirmed a PL011 UART at this address, and the
        // firmware maps devices 1:1 (address = physical address).
        unsafe {
            let flags = (uart + PL011_FLAGS) as *const u32;
            while core::ptr::read_volatile(flags) & PL011_FLAGS_TXFF != 0 {}
            core::ptr::write_volatile((uart + PL011_DATA) as *mut u32, c.into());
        }
    }
    let _ = c; // (without LOADER_DEBUG, nothing above uses c)
}

// ---- Reading ACPI tables --------------------------------------------------

/// The address of an ACPI table (or a place inside one). ACPI fields are often
/// not aligned to their size, so each is read "unaligned" (byte by byte if
/// need be), which is always safe for the CPU.
#[derive(Clone, Copy)]
struct Acpi(*const u8);

impl Acpi {
    fn read<T: Copy>(self, offset: usize) -> T {
        // SAFETY: Acpi values only come from the firmware's tables, which we
        // trust to be what the ACPI specification says.
        unsafe { self.0.add(offset).cast::<T>().read_unaligned() }
    }
    // The same, for each size of number we read.
    fn u8(self, offset: usize) -> u8 { self.read(offset) }
    fn u16(self, offset: usize) -> u16 { self.read(offset) }
    fn u32(self, offset: usize) -> u32 { self.read(offset) }
    fn u64(self, offset: usize) -> u64 { self.read(offset) }
    /// The place `offset` bytes further on.
    fn at(self, offset: usize) -> Acpi {
        Acpi(self.0.wrapping_add(offset))
    }
}

/// The XSDT: the list of all ACPI tables. UEFI publishes where it is in its
/// "configuration table", under the ACPI 2.0 GUID. None if there's no ACPI.
fn find_xsdt() -> Option<Acpi> {
    let system = system();
    for i in 0..system.number_of_table_entries as usize {
        // SAFETY: the firmware's table has number_of_table_entries entries.
        let entry = unsafe { &*system.configuration_table.add(i) };
        if entry.vendor_guid == ACPI_20_GUID {
            let rsdp = Acpi(entry.vendor_table);
            return Some(Acpi(rsdp.u64(RSDP_XSDT_ADDRESS) as *const u8));
        }
    }
    None
}

/// The ACPI table with this 4-letter signature ("DBG2", "MCFG"...). The XSDT
/// is a header followed by 8-byte addresses, one per table.
fn find_acpi_table(signature: &[u8; 4]) -> Option<Acpi> {
    let xsdt = find_xsdt()?;
    let length = xsdt.u32(ACPI_LENGTH) as usize;
    let mut offset = ACPI_HEADER_SIZE;
    while offset + 8 <= length {
        let table = Acpi(xsdt.u64(offset) as *const u8);
        if table.u32(0) == u32::from_le_bytes(*signature) {
            return Some(table);
        }
        offset += 8;
    }
    None
}

/// The address of the first serial port in the DBG2 table, or 0 if there's none.
fn dbg2_serial_address() -> u64 {
    let Some(dbg2) = find_acpi_table(b"DBG2") else {
        return 0;
    };
    let mut device = dbg2.at(dbg2.u32(DBG2_DEVICE_OFFSET) as usize);
    for _ in 0..dbg2.u32(DBG2_DEVICE_COUNT) {
        if device.u16(DEVICE_PORT_TYPE) == PORT_TYPE_SERIAL {
            let address = device.at(device.u16(DEVICE_ADDRESS_OFFSET).into());
            return address.u64(ADDRESS_FIELD);
        }
        device = device.at(device.u16(DEVICE_LENGTH).into());
    }
    0
}

/// Where PCIe's configuration space is (the first MCFG entry), for the USB
/// driver (PRD 0010 PCI-5). No MCFG table: pcie_ecam stays 0.
fn find_pcie(info: &mut BootInfo) {
    if let Some(mcfg) = find_acpi_table(b"MCFG")
        && mcfg.u32(ACPI_LENGTH) as usize >= MCFG_FIRST_ENTRY + MCFG_ENTRY_SIZE
    {
        let entry = mcfg.at(MCFG_FIRST_ENTRY);
        info.pcie_ecam = entry.u64(0);
        info.pcie_first_bus = entry.u8(MCFG_START_BUS).into();
        info.pcie_last_bus = entry.u8(MCFG_END_BUS).into();
    }
}

/// Where the GIC is (PRD 0011 GIC-3): the MADT's GIC entries. Only the first
/// CPU interface counts: that's core 0's, the one Heniek runs on.
fn find_gic(info: &mut BootInfo) {
    let Some(madt) = find_acpi_table(b"APIC") else {
        return;
    };
    let length = madt.u32(ACPI_LENGTH) as usize;
    let mut own_gicr = 0; // core 0's redistributor, from its GICC entry
    let mut at = MADT_FIRST_ENTRY;
    // Each entry says how long it is; a length below 2 would loop forever.
    while at + 2 <= length && madt.u8(at + 1) >= 2 {
        let entry = madt.at(at);
        match entry.u8(0) {
            MADT_GICD => {
                info.gicd = entry.u64(GICD_BASE);
                info.gic_version = entry.u8(GICD_VERSION).into();
            }
            MADT_GICR if info.gicr == 0 => info.gicr = entry.u64(GICR_BASE),
            MADT_GICC if info.gicc == 0 => {
                info.gicc = entry.u64(GICC_BASE);
                own_gicr = entry.u64(GICC_GICR_BASE);
            }
            _ => {}
        }
        at += usize::from(entry.u8(1));
    }
    if info.gicr == 0 {
        info.gicr = own_gicr; // no redistributor range: use the one in GICC
    }
}

// ---- The screen (PAR-1, PAR-5) ---------------------------------------------

/// Can the kernel draw in this mode? Only with 32-bit pixels in one of the two
/// byte orders it knows, not "bit masks" or "BLT only" (no framebuffer at all).
fn usable(mode: &GopModeInfo) -> bool {
    mode.pixel_format == efi::PIXEL_RGBX || mode.pixel_format == efi::PIXEL_BGRX
}

fn pixels(mode: &GopModeInfo) -> u64 {
    u64::from(mode.width) * u64::from(mode.height)
}

/// The firmware's screen (GOP), or the status of the failed search.
fn find_gop() -> Result<*mut Gop, Status> {
    let mut gop: *mut Gop = null_mut();
    // SAFETY: a firmware call, with a GUID and a place for the answer.
    let status = unsafe {
        (boot_services().locate_protocol)(&GOP_GUID, null_mut(), (&raw mut gop).cast())
    };
    if status == SUCCESS && !gop.is_null() { Ok(gop) } else { Err(status) }
}

/// Find the screen, switch to the biggest usable mode up to 1920x1080 if it's
/// bigger than the current one, and note the framebuffer in the boot info.
/// Switching modes clears the screen, so this runs before we print anything.
fn find_screen(info: &mut BootInfo) {
    let Ok(gop) = find_gop() else {
        return; // no screen: info.pixel_format stays PIXELS_NONE
    };
    // SAFETY: the firmware's GOP, its current mode, and the mode descriptions
    // it gives us are all valid while boot services run.
    unsafe {
        let current = &*(*gop).current;
        let (mut best, modes) = (current.mode, current.max_mode);
        let mut best_pixels = pixels(&*current.info);
        for number in 0..modes {
            let mut size = 0;
            let mut mode = null();
            if ((*gop).query_mode)(gop, number, &mut size, &mut mode) == SUCCESS {
                let mode = &*mode;
                if usable(mode) && mode.width <= LARGEST_WIDTH && mode.height <= LARGEST_HEIGHT
                    && pixels(mode) > best_pixels
                {
                    best = number;
                    best_pixels = pixels(mode);
                }
            }
        }
        if best != current.mode {
            ((*gop).set_mode)(gop, best); // if it fails, the current mode stays: fine too
        }

        let current = &*(*gop).current; // read again: set_mode changed it
        let mode = &*current.info;
        if !usable(mode) {
            return;
        }
        info.pixel_format = if mode.pixel_format == efi::PIXEL_RGBX {
            boot_info::PIXELS_RGBX
        } else {
            boot_info::PIXELS_BGRX
        };
        info.framebuffer = current.framebuffer_base;
        info.framebuffer_size = current.framebuffer_size;
        info.width = mode.width;
        info.height = mode.height;
        info.pixels_per_line = mode.pixels_per_line;
    }
}

// ---- The memory map --------------------------------------------------------

/// Ask for the memory map, into MEMORY_MAP. Returns the status, the map's
/// "key", its size in bytes, and the size of one entry.
fn get_memory_map() -> (Status, u64, u64, u64) {
    let (mut key, mut size, mut step, mut version) = (0, MEMORY_MAP_BYTES as u64, 0, 0);
    // SAFETY: a firmware call, with our buffer and its true size.
    let status = unsafe {
        (boot_services().get_memory_map)(
            &mut size,
            MEMORY_MAP.as_ptr().cast(),
            &mut key,
            &mut step,
            &mut version,
        )
    };
    (status, key, size, step)
}

/// Print the free RAM ranges: what to look at if the kernel's memory isn't free.
fn print_free_memory() {
    let (status, _, size, step) = get_memory_map();
    if status != SUCCESS {
        return;
    }
    print!("Free memory ranges:\n");
    let mut offset = 0;
    while offset < size {
        // SAFETY: the firmware wrote `size` bytes of entries, `step` bytes
        // apart (each at least a MemoryDescriptor, and 8-byte aligned).
        let entry = unsafe {
            &*MEMORY_MAP.as_ptr().cast::<u8>().add(offset as usize).cast::<efi::MemoryDescriptor>()
        };
        if entry.kind == efi::CONVENTIONAL_MEMORY {
            let end = entry.physical_start + entry.number_of_pages * efi::PAGE_SIZE;
            print!("  ", Hex(entry.physical_start), " - ", Hex(end), "\n");
        }
        offset += step;
    }
}

// ---- The entry point: the firmware calls this ------------------------------

// `no_mangle` keeps the name as it is, so the linker finds the entry point.
#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(image: Handle, system_table: *const SystemTable) -> Status {
    SYSTEM_TABLE.set(system_table);
    // Filled in below, copied below the kernel in step 4. All zeros means
    // "nothing found" (PIXELS_NONE, no PCIe, no GIC).
    // SAFETY: BootInfo holds only numbers, for which all zeros is valid.
    let mut info: BootInfo = unsafe { core::mem::zeroed() };

    // 1. The screen first: changing its mode would wipe what we print.
    find_screen(&mut info);
    print!("\nHeniek EFI loader: starting Heniek.\n");
    if info.pixel_format != boot_info::PIXELS_NONE {
        print!("Its console: the serial port, and this screen (", Dec(info.width), "x");
        print!(Dec(info.height), ") once it starts.\n");
    } else {
        print!("No usable screen (GOP): Heniek's console is the serial port only.\n");
    }

    // 2. Is the UART where the board file says? Fail loudly if not.
    let uart = dbg2_serial_address();
    #[cfg(loader_debug)]
    {
        ECHO_TO_SERIAL.set(uart == board::UART_BASE);
        probe::probe_machine(); // before anything can stop us: the report is most useful then
    }
    if uart != 0 && uart != board::UART_BASE {
        print!("ERROR: the firmware says the UART is at ", Hex(uart), ", but board/");
        print!(board::NAME, " says ", Hex(board::UART_BASE), ".\n");
        return efi::UNSUPPORTED;
    }

    // 3. Claim the kernel's and the shell's memory, at their fixed addresses.
    let mut address = MEMORY_START;
    let pages = (MEMORY_END - MEMORY_START) / efi::PAGE_SIZE;
    // SAFETY: a firmware call; it only gives us the memory if it's free.
    let status = unsafe {
        (boot_services().allocate_pages)(ALLOCATE_ADDRESS, LOADER_DATA, pages, &mut address)
    };
    if status != SUCCESS {
        print!("ERROR: memory ", Hex(MEMORY_START), " - ", Hex(MEMORY_END));
        print!(" isn't free (status ", Hex(status), ").\n");
        print_free_memory();
        return status;
    }
    #[cfg(loader_debug)]
    print_free_memory();

    // 4. Copy the kernel to its address, and the boot info record below it.
    // One byte at a time, and "volatile" so the compiler keeps this simple loop
    // instead of calling its own (bigger) memcpy. 40 KiB take no time anyway.
    for (offset, byte) in KERNEL.iter().enumerate() {
        // SAFETY: step 3 gave us this memory.
        unsafe { ((KERNEL_BASE as usize + offset) as *mut u8).write_volatile(*byte) };
    }
    find_pcie(&mut info);
    find_gic(&mut info);
    info.magic = boot_info::MAGIC;
    info.version = boot_info::VERSION;
    // SAFETY: also ours since step 3: the page below the kernel.
    unsafe { (BOOT_INFO_ADDRESS as *mut BootInfo).write(info) };
    print!("Kernel copied to ", Hex(KERNEL_BASE), " (", Dec(KERNEL.len() as u64));
    print!(" bytes). Handing over.\n");

    // 5. Say goodbye to the firmware. ExitBootServices needs the "key" of
    // the latest memory map. If anything changed the map in between, the
    // call fails, and the specification says: get the map again and retry.
    // No printing in between: that could change the map again.
    let mut status = SUCCESS;
    for _ in 0..EXIT_ATTEMPTS {
        let key;
        (status, key, _, _) = get_memory_map();
        if status == SUCCESS {
            // SAFETY: a firmware call; afterwards we never call it again.
            status = unsafe { (boot_services().exit_boot_services)(image, key) };
        }
        if status == SUCCESS || status == efi::BUFFER_TOO_SMALL {
            break;
        }
    }
    if status != SUCCESS {
        print!("ERROR: ExitBootServices failed (status ", Hex(status), ").\n");
        return efi::LOAD_ERROR;
    }

    // 6. The firmware is gone. Switch the MMU and caches off, and jump
    // (efi/handoff.rs).
    // SAFETY: the kernel and its boot info are in place, in memory we own.
    unsafe { handoff::efi_handoff(KERNEL_BASE, MEMORY_START, MEMORY_END, BOOT_INFO_ADDRESS) }
}

/// A panic (a bug in the loader): say so, and stop. Rust requires this
/// function, but the compiler finds no way for the loader to panic, so it
/// isn't even in BOOTAA64.EFI (it would bring 2 KiB of formatting otherwise).
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    print!("\nHeniek EFI loader: internal error (panic).\n");
    loop {
        core::hint::spin_loop();
    }
}
