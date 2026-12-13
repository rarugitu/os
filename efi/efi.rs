//! efi.rs — the few pieces of UEFI that the loader uses
//!
//! UEFI firmware hands an EFI application one big structure, the "system
//! table", full of pointers to function tables. Real projects use the
//! thousands of lines of EDK2's headers (or the `uefi` crate) for this. We only
//! need a handful of entries, so we spell out just those, in exactly the order
//! the UEFI specification lists them. Unused entries are plain `usize` slots,
//! named with a leading `_`, that keep the later ones at the right offset.
//! `#[repr(C)]` makes Rust lay each structure out exactly as C would, which is
//! what the firmware expects.
//!
//! The firmware's functions are called through these tables. `extern "efiapi"`
//! is UEFI's calling convention; on AArch64 it is simply the normal C one.
//! Calling them is `unsafe`: Rust can't check what's on the other side.
//!
//! Read next: efi/loader.rs, which uses them.
//! Reference: UEFI Specification 2.10, chapters 4 (system table), 7 (boot
//!            services) and 12.9 (Graphics Output Protocol).

/// 0 = success; errors have the top bit set.
pub type Status = u64;
/// An opaque "thing" the firmware knows about (our program, a device...).
pub type Handle = *mut u8;
/// A GUID (a 128-bit name for a protocol or a table), as its bytes in memory.
pub type Guid = [u8; 16];

pub const SUCCESS: Status = 0;
const ERROR_BIT: Status = 1 << 63;
pub const LOAD_ERROR: Status = ERROR_BIT | 1;
pub const UNSUPPORTED: Status = ERROR_BIT | 3;
pub const BUFFER_TOO_SMALL: Status = ERROR_BIT | 5;

/// AllocatePages: "give me exactly this address" (not "anywhere").
pub const ALLOCATE_ADDRESS: u32 = 2;
/// The memory type we claim: "data belonging to a loaded program".
pub const LOADER_DATA: u32 = 2;
/// The memory-map type of free RAM ("conventional memory").
pub const CONVENTIONAL_MEMORY: u32 = 7;
pub const PAGE_SIZE: u64 = 4096;

/// The text console (on Parallels: the VM window; on QEMU: the serial port).
#[repr(C)]
pub struct TextOutput {
    _reset: usize,
    /// Print a zero-terminated UTF-16 string.
    pub output_string: unsafe extern "efiapi" fn(*mut TextOutput, *const u16) -> Status,
}

/// One entry of the memory map: a range of physical memory and what it's used for.
#[repr(C)]
pub struct MemoryDescriptor {
    pub kind: u32, // CONVENTIONAL_MEMORY = free; repr(C) adds 4 bytes of padding after it
    pub physical_start: u64,
    _virtual_start: u64,
    pub number_of_pages: u64,
    _attributes: u64,
}

/// Boot services: what the firmware offers until ExitBootServices().
#[repr(C)]
pub struct BootServices {
    _header: [u64; 3], // every UEFI table starts with a 24-byte header
    _raise_and_restore_tpl: [usize; 2],
    /// (type, memory type, pages, address): claim whole 4 KiB pages.
    pub allocate_pages: unsafe extern "efiapi" fn(u32, u32, u64, *mut u64) -> Status,
    _free_pages: usize,
    /// (size of the buffer, buffer, map key, descriptor size, descriptor version).
    pub get_memory_map:
        unsafe extern "efiapi" fn(*mut u64, *mut u8, *mut u64, *mut u64, *mut u32) -> Status,
    _unused: [usize; 21], // allocate_pool ... unload_image: 21 services we don't use
    /// (our image's handle, the memory map's key): "I take over the machine now".
    pub exit_boot_services: unsafe extern "efiapi" fn(Handle, u64) -> Status,
    _unused2: [usize; 10], // get_next_monotonic_count ... locate_handle_buffer
    /// "Find me any implementation of the protocol with this GUID."
    pub locate_protocol: unsafe extern "efiapi" fn(*const Guid, *mut u8, *mut *mut u8) -> Status,
}

// ---- The Graphics Output Protocol (GOP): the firmware's screen -------------
// UEFI describes the screen as a framebuffer (one 32-bit value per pixel)
// plus a list of "modes" (resolutions).

// How the 4 bytes of a pixel are laid out.
pub const PIXEL_RGBX: u32 = 0; // red, green, blue, unused: 8 bits each
pub const PIXEL_BGRX: u32 = 1; // blue, green, red, unused
pub const PIXEL_BIT_MASK: u32 = 2; // described by four masks (pixel_masks)

#[repr(C)]
pub struct GopModeInfo {
    _version: u32,
    pub width: u32,           // visible pixels per line
    pub height: u32,          // visible lines
    pub pixel_format: u32,    // PIXEL_... (3: no framebuffer, "BLT only")
    _pixel_masks: [u32; 4],   // red, green, blue, reserved (PIXEL_BIT_MASK only)
    pub pixels_per_line: u32, // the framebuffer's stride: can be more than width
}

#[repr(C)]
pub struct GopMode {
    pub max_mode: u32,            // modes are numbered 0 .. max_mode - 1
    pub mode: u32,                // the current one
    pub info: *const GopModeInfo, // details of the current one
    _info_size: u64,
    pub framebuffer_base: u64, // physical address of pixel (0, 0)
    pub framebuffer_size: u64, // in bytes
}

#[repr(C)]
pub struct Gop {
    /// (self, mode number, size of the answer, the answer).
    pub query_mode:
        unsafe extern "efiapi" fn(*mut Gop, u32, *mut u64, *mut *const GopModeInfo) -> Status,
    pub set_mode: unsafe extern "efiapi" fn(*mut Gop, u32) -> Status,
    _blt: usize,
    pub current: *const GopMode,
}

/// An entry of the "configuration table": a GUID naming a table, and where it is.
#[repr(C)]
pub struct ConfigurationTable {
    pub vendor_guid: Guid,
    pub vendor_table: *const u8,
}

/// The system table: the loader's starting point.
#[repr(C)]
pub struct SystemTable {
    _header: [u64; 3],
    _firmware_vendor: usize,
    _firmware_revision: u32,
    _console_in_handle: usize,
    _console_in: usize,
    _console_out_handle: usize,
    pub console_out: *mut TextOutput,
    _standard_error_handle: usize,
    _standard_error: usize,
    _runtime_services: usize,
    pub boot_services: *const BootServices,
    pub number_of_table_entries: u64,
    pub configuration_table: *const ConfigurationTable,
}
