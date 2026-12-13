//! mmu.rs — page tables and turning on the MMU (Memory Management Unit)
//!
//! With the MMU off (M1, M2), every address the CPU uses goes straight to
//! memory, and any code can read or write anything. With the MMU on, every
//! access is first looked up in "page tables" that we write. They say, for
//! each piece of memory:
//!   - which physical address it is (Heniek maps every address to itself: an
//!     "identity map", so turning the MMU on changes no addresses),
//!   - who may use it: the kernel only (EL1), or the user program too (EL0),
//!   - what may be done with it: read, write, execute.
//! An access the tables forbid doesn't happen. Instead the CPU raises an
//! exception, and the kernel decides what to do. That's the whole basis of
//! kernel/user isolation (PRD 0005).
//!
//! Heniek's memory map once the MMU is on:
//!
//! ```text
//! devices     2 MiB blocks     EL1 only, never executable (the UART, ...)
//! kernel      one 2 MiB block, split into 4 KiB pages:
//!               code + constants   EL1 read-only + executable
//!               data, bss, stack   EL1 read/write, never executable
//!               DMA pages          the same, but not cached: memory a device
//!                                  (the USB controller) reads and writes too
//!               guard page         not mapped: a stack overflow faults
//!               everything else    not mapped
//! user        one 2 MiB block  EL0 + EL1 read/write, EL0-executable,
//!                              never executable by the kernel (PXN)
//! regions     2 MiB blocks     found at boot (add_region): the screen's
//!                              framebuffer (not cached, PRD 0009) and the
//!                              USB controller's registers (device, PRD 0010).
//!                              EL1 only, never executable
//! anything else: not mapped -> any access faults
//! ```
//!
//! How the CPU finds a translation (4 KiB granule, 48-bit addresses):
//!
//! ```text
//! address bits:   [47:39]        [38:30]        [29:21]        [20:12]      [11:0]
//!                 level-0 index  level-1 index  level-2 index  level-3 index offset
//!                     |              |              |              |
//! TTBR0_EL1 --> level 0 ------> level 1 ------> level 2 ------> level 3 --> 4 KiB page
//!               512 x 512 GiB   512 x 1 GiB     512 x 2 MiB     512 x 4 KiB
//! ```
//!
//! A level-2 entry can point to a level-3 table, or describe a whole 2 MiB
//! "block" directly (fewer tables). We use blocks everywhere except the
//! kernel's block, where we need per-page permissions. (Under UEFI, QEMU puts
//! the USB controller at 512 GiB, so the walk starts at level 0.)
//!
//! Example: the user program's first byte on QEMU, 0x4020_0000:
//!   bits [47:39] = 0   -> level-0 entry 0 (the first 512 GiB)
//!   bits [38:30] = 1   -> level-1 entry 1 (the GiB from 0x4000_0000)
//!   bits [29:21] = 1   -> level-2 entry 1: a 2 MiB block, EL0 read/write
//!   bits [20:0]  = 0   -> offset 0 inside that block
//!
//! Read next: kernel/user_loader.rs, which puts the shell into the user block.
//! Reference: Arm ARM, D8 "The AArch64 Virtual Memory System Architecture".

use super::{dsb_ish, isb, read_sysreg, write_sysreg};
use crate::board;
use crate::lib::global::Global;

const PAGE_SIZE: u64 = 4096;
const BLOCK_SIZE: u64 = 2 * 1024 * 1024; // 2 MiB, one level-2 entry
const LEVEL0_SHIFT: u64 = 39; // 512 GiB, one level-0 entry
const LEVEL1_SHIFT: u64 = 30; // 1 GiB, one level-1 entry
const ENTRIES_PER_TABLE: usize = 512;

/// The user program's memory area: one 2 MiB block starting at __user_base (linker.ld).
pub const USER_MEMORY_SIZE: u64 = BLOCK_SIZE;

// ---- Bits of a page-table entry ("descriptor") ----------------------
const DESC_VALID: u64 = 1 << 0; // the entry is in use
const DESC_TABLE: u64 = 3 << 0; // levels 0-2: points to a next-level table
const DESC_BLOCK: u64 = 1 << 0; // level 2: maps a whole 2 MiB block
const DESC_PAGE: u64 = 3 << 0; // level 3: maps one 4 KiB page
const DESC_ATTR_DEVICE: u64 = 0 << 2; // memory type: MAIR slot 0 (device)
const DESC_ATTR_NORMAL: u64 = 1 << 2; // memory type: MAIR slot 1 (normal RAM)
const DESC_ATTR_UNCACHED: u64 = 2 << 2; // memory type: MAIR slot 2 (normal, not cached)
const DESC_AP_KERNEL_RW: u64 = 0 << 6; // access: EL1 read/write, EL0 nothing
const DESC_AP_ALL_RW: u64 = 1 << 6; // access: EL1 and EL0 read/write
const DESC_AP_KERNEL_RO: u64 = 2 << 6; // access: EL1 read-only, EL0 nothing
const DESC_INNER_SHAREABLE: u64 = 3 << 8; // RAM shared coherently between cores
const DESC_ACCESS_FLAG: u64 = 1 << 10; // "has been accessed": must be set, or the first access faults
const DESC_PXN: u64 = 1 << 53; // Privileged eXecute Never: EL1 can't run code here
const DESC_UXN: u64 = 1 << 54; // User eXecute Never: EL0 can't run code here

/// Bits 47:12 of a table entry hold the next table's address.
const DESC_ADDRESS_MASK: u64 = 0x0000_ffff_ffff_f000;

// The complete entries we use, built from the bits above.
const KERNEL_CODE: u64 = DESC_PAGE | DESC_ATTR_NORMAL | DESC_INNER_SHAREABLE | DESC_ACCESS_FLAG
    | DESC_AP_KERNEL_RO | DESC_UXN;
const KERNEL_DATA: u64 = DESC_PAGE | DESC_ATTR_NORMAL | DESC_INNER_SHAREABLE | DESC_ACCESS_FLAG
    | DESC_AP_KERNEL_RW | DESC_UXN | DESC_PXN;
const KERNEL_DMA: u64 =
    DESC_PAGE | DESC_ATTR_UNCACHED | DESC_ACCESS_FLAG | DESC_AP_KERNEL_RW | DESC_UXN | DESC_PXN;
const USER_MEMORY: u64 = DESC_BLOCK | DESC_ATTR_NORMAL | DESC_INNER_SHAREABLE | DESC_ACCESS_FLAG
    | DESC_AP_ALL_RW | DESC_PXN;
const DEVICE_MEMORY: u64 =
    DESC_BLOCK | DESC_ATTR_DEVICE | DESC_ACCESS_FLAG | DESC_AP_KERNEL_RW | DESC_UXN | DESC_PXN;
const FRAMEBUFFER_MEMORY: u64 =
    DESC_BLOCK | DESC_ATTR_UNCACHED | DESC_ACCESS_FLAG | DESC_AP_KERNEL_RW | DESC_UXN | DESC_PXN;

// ---- System register values -----------------------------------------

/// MAIR_EL1 (Memory Attribute Indirection Register): 8 slots of memory types
/// that entries refer to by number (DESC_ATTR_*).
///   slot 0 = 0x04 "Device-nGnRE": no caching, no merging or reordering of
///            accesses: what device registers need.
///   slot 1 = 0xff "Normal, write-back cacheable": ordinary fast RAM.
///   slot 2 = 0x44 "Normal, non-cacheable": for the screen's framebuffer
///            (PRD 0009 SCR-3). Writes go straight to memory, where the GPU
///            reads them, but the CPU may still merge neighbouring writes into
///            bigger ones ("write combining"), which keeps drawing fast.
const MAIR_DEVICE_NGNRE: u64 = 0x04;
const MAIR_NORMAL_WB: u64 = 0xff;
const MAIR_NORMAL_NC: u64 = 0x44;
const MAIR_VALUE: u64 = (MAIR_NORMAL_NC << 16) | (MAIR_NORMAL_WB << 8) | MAIR_DEVICE_NGNRE;

// TCR_EL1 (Translation Control Register): the shape of our tables.
const TCR_T0SZ_48_BITS: u64 = 16 << 0; // addresses are 64 - 16 = 48 bits: walks start at level 0
const TCR_IRGN0_WB: u64 = 1 << 8; // table walks use the inner cache...
const TCR_ORGN0_WB: u64 = 1 << 10; // ...and the outer cache
const TCR_SH0_INNER: u64 = 3 << 12; // tables are inner-shareable
const TCR_TG0_4K: u64 = 0 << 14; // 4 KiB pages
const TCR_EPD1_DISABLE: u64 = 1 << 23; // no TTBR1 (high-address) tables: walks there fault
const TCR_IPS_SHIFT: u64 = 32; // physical address size, copied from the CPU's ID register

// SCTLR_EL1 bits we turn on.
const SCTLR_M: u64 = 1 << 0; // MMU on
const SCTLR_C: u64 = 1 << 2; // data cache on
const SCTLR_I: u64 = 1 << 12; // instruction cache on

// ---- The tables themselves ------------------------------------------

/// One table: 512 entries, 4 KiB aligned as the CPU requires.
#[repr(C, align(4096))]
#[derive(Clone, Copy)]
struct Table([u64; ENTRIES_PER_TABLE]);

/// Ten tables are enough: one level-0, two level-1 (one per 512 GiB we use),
/// up to six level-2 (one per GiB we use), one level-3. They live in .bss, so
/// they start zeroed: an all-zero entry is "not valid", i.e. nothing mapped.
const MAX_TABLES: usize = 10;
static TABLES: Global<[Table; MAX_TABLES]> = Global::new([Table([0; ENTRIES_PER_TABLE]); MAX_TABLES]);
static TABLES_USED: Global<usize> = Global::new(0);

/// The kinds of region for `add_region`.
#[derive(Clone, Copy, PartialEq)]
pub enum RegionKind {
    Device,      // device registers: no caching, accesses in order
    Framebuffer, // a screen: normal memory, not cached
}

/// Regions found at boot, mapped by `init`: the framebuffer, the PCIe
/// controller and window, USB, the GIC, and a spare.
const MAX_REGIONS: usize = 6;
#[derive(Clone, Copy)]
struct Region {
    base: u64,
    size: u64,
    kind: RegionKind,
}
static REGIONS: Global<[Option<Region>; MAX_REGIONS]> = Global::new([None; MAX_REGIONS]);

// Addresses from linker.ld. Only their addresses mean something (`&raw const`),
// never their contents.
unsafe extern "C" {
    static __kernel_start: u8;
    static __readonly_end: u8;
    static __data_start: u8;
    static __stack_guard_page: u8;
    static __kernel_stack_bottom: u8;
    static __kernel_stack_top: u8;
    static __kernel_end: u8;
    static __user_base: u8;
    static __dma_start: u8;
    static __dma_end: u8;
}

/// The address of a linker-script symbol, as a number.
macro_rules! linker_address {
    ($symbol:ident) => {
        &raw const $symbol as u64
    };
}

/// Where user memory starts (linker.ld's __user_base).
pub fn user_base() -> u64 {
    linker_address!(__user_base)
}

/// Where the kernel starts and ends in memory (code, data, stacks).
pub fn kernel_start() -> u64 {
    linker_address!(__kernel_start)
}

pub fn kernel_end() -> u64 {
    linker_address!(__kernel_end)
}

/// A fresh, empty table; its index in TABLES.
fn allocate_table() -> *mut u64 {
    let used = TABLES_USED.get();
    if used == MAX_TABLES {
        panic!("mmu: out of page tables");
    }
    TABLES_USED.set(used + 1);
    TABLES.with(|tables| tables[used].0.as_mut_ptr())
}

/// The next-level table that entry `index` of `table` points to, created on first use.
fn next_table(table: *mut u64, index: u64) -> *mut u64 {
    // SAFETY: `table` is one of TABLES, 512 entries long, and the index is
    // reduced to 0..511; nothing else holds a reference into TABLES.
    unsafe {
        let entry = table.add(index as usize % ENTRIES_PER_TABLE);
        if *entry & DESC_VALID == 0 {
            *entry = allocate_table() as u64 | DESC_TABLE;
        }
        (*entry & DESC_ADDRESS_MASK) as *mut u64
    }
}

/// The level-2 entry responsible for `address`: level 0 -> level 1 -> level 2.
fn level2_entry(level0: *mut u64, address: u64) -> *mut u64 {
    let level1 = next_table(level0, address >> LEVEL0_SHIFT);
    let level2 = next_table(level1, address >> LEVEL1_SHIFT);
    // SAFETY: a 512-entry table, and the index is reduced to 0..511.
    unsafe { level2.add((address / BLOCK_SIZE) as usize % ENTRIES_PER_TABLE) }
}

/// Map `size` bytes from `address` (both multiples of 2 MiB) as 2 MiB blocks.
fn map_blocks(level0: *mut u64, address: u64, size: u64, attributes: u64) {
    for block in (address..address + size).step_by(BLOCK_SIZE as usize) {
        // SAFETY: level2_entry points into one of our tables.
        unsafe { *level2_entry(level0, block) = block | attributes };
    }
}

/// Decide what a 4 KiB page inside the kernel's block should be (MMU-6, MMU-7).
fn kernel_page_attributes(page: u64) -> u64 {
    let inside = |start: u64, end: u64| page >= start && page < end;
    if inside(linker_address!(__kernel_start), linker_address!(__readonly_end)) {
        KERNEL_CODE // code and constants: read-only, executable
    } else if inside(linker_address!(__dma_start), linker_address!(__dma_end)) {
        KERNEL_DMA // shared with the USB controller: not cached (PRD 0010)
    } else if inside(linker_address!(__data_start), linker_address!(__stack_guard_page)) {
        KERNEL_DATA // variables, page tables, panic stack
    } else if inside(linker_address!(__kernel_stack_bottom), linker_address!(__kernel_stack_top)) {
        KERNEL_DATA // the kernel stack
    } else {
        0 // not mapped: the guard page, and the unused rest of the block
    }
}

/// Map the kernel's 2 MiB block page by page, through a level-3 table.
fn map_kernel(level0: *mut u64) {
    let block = kernel_start() & !(BLOCK_SIZE - 1);
    if kernel_end() > block + BLOCK_SIZE {
        panic!("mmu: the kernel doesn't fit in one 2 MiB block");
    }
    let level3 = allocate_table();
    for i in 0..ENTRIES_PER_TABLE {
        let page = block + i as u64 * PAGE_SIZE;
        let attributes = kernel_page_attributes(page);
        // SAFETY: i < 512, the table's length.
        unsafe { *level3.add(i) = if attributes != 0 { page | attributes } else { 0 } };
    }
    // SAFETY: level2_entry points into one of our tables.
    unsafe { *level2_entry(level0, block) = level3 as u64 | DESC_TABLE };
}

/// Before `init`: also map this range, found at boot (a framebuffer, a PCI
/// device's registers), kernel-only, as whole 2 MiB blocks.
pub fn add_region(base: u64, size: u64, kind: RegionKind) {
    REGIONS.with(|regions| match regions.iter_mut().find(|region| region.is_none()) {
        Some(free) => *free = Some(Region { base, size, kind }),
        None => panic!("mmu: too many regions"),
    });
}

/// Map a region as whole 2 MiB blocks around it. A block has one memory type
/// and one set of permissions, so it may only be shared with a region of the
/// same kind (two devices in one block, say), never with the kernel or the shell.
fn map_region(level0: *mut u64, region: Region) {
    let attributes = match region.kind {
        RegionKind::Framebuffer => FRAMEBUFFER_MEMORY,
        RegionKind::Device => DEVICE_MEMORY,
    };
    let first = region.base & !(BLOCK_SIZE - 1);
    let end = (region.base + region.size + BLOCK_SIZE - 1) & !(BLOCK_SIZE - 1);
    for block in (first..end).step_by(BLOCK_SIZE as usize) {
        let entry = level2_entry(level0, block);
        // SAFETY: level2_entry points into one of our tables.
        unsafe {
            if *entry & DESC_VALID != 0 && *entry != block | attributes {
                panic!("mmu: the region at {:x} overlaps memory that's already mapped", region.base);
            }
            *entry = block | attributes;
        }
    }
}

/// Load the tables into the CPU and switch the MMU and caches on (MMU-5).
fn enable_mmu(level0: *mut u64) {
    // The CPU's maximum physical address size (ID_AA64MMFR0_EL1.PARange).
    let physical_address_size = read_sysreg!(id_aa64mmfr0_el1) & 0xf;

    // SAFETY: the tables map the kernel's code at the same addresses as now
    // (an identity map), so execution simply continues after the switch.
    unsafe {
        write_sysreg!(mair_el1, MAIR_VALUE);
        write_sysreg!(tcr_el1, TCR_T0SZ_48_BITS | TCR_IRGN0_WB | TCR_ORGN0_WB | TCR_SH0_INNER
            | TCR_TG0_4K | TCR_EPD1_DISABLE | (physical_address_size << TCR_IPS_SHIFT));
        write_sysreg!(ttbr0_el1, level0 as u64); // "Translation Table Base Register 0"
        isb();

        // Forget any old translations the CPU might have cached (the TLB,
        // "Translation Lookaside Buffer"), and any stale instructions.
        core::arch::asm!("tlbi vmalle1", "ic iallu", options(nostack));
        dsb_ish();
        isb();

        // The moment of truth. Because every address maps to itself, the next
        // instruction is found at the same address as before.
        write_sysreg!(sctlr_el1, read_sysreg!(sctlr_el1) | SCTLR_M | SCTLR_C | SCTLR_I);
        isb();
    }
}

/// Build the page tables and switch the MMU and caches on.
pub fn init() {
    let level0 = allocate_table();

    map_blocks(level0, board::DEVICE_BASE, board::DEVICE_SIZE, DEVICE_MEMORY);
    map_kernel(level0);
    map_blocks(level0, user_base(), USER_MEMORY_SIZE, USER_MEMORY);
    for region in REGIONS.get().into_iter().flatten() {
        map_region(level0, region);
    }

    // Make sure the table writes have reached memory before the MMU reads them.
    dsb_ish();
    enable_mmu(level0);
}

/// The smallest data cache line, in bytes. CTR_EL0 (Cache Type Register) bits
/// 19:16 hold its log2, counted in 4-byte words.
fn data_cache_line() -> u64 {
    4 << ((read_sysreg!(ctr_el0) >> 16) & 0xf)
}

/// Every cache line in [start, start + length), by address.
fn cache_lines(start: u64, length: u64) -> impl Iterator<Item = u64> {
    let line = data_cache_line();
    ((start & !(line - 1))..start + length).step_by(line as usize)
}

/// Before another device (the Pi's GPU) reads memory we wrote, push our writes
/// out of the data cache ("clean"); after it wrote memory we want to read,
/// throw away our old cached copy ("invalidate"). "dc civac" does both, line by
/// line, all the way to RAM ("the Point of Coherency").
pub fn cache_clean_invalidate(start: u64, length: u64) {
    for address in cache_lines(start, length) {
        // SAFETY: cache maintenance doesn't change memory's contents.
        unsafe { core::arch::asm!("dc civac, {}", in(reg) address, options(nostack)) };
    }
    dsb_ish();
}

/// After writing instructions into memory (copying the shell), the CPU's
/// instruction cache may still hold whatever was there before. Push the new
/// bytes out of the data cache ("clean"), then throw away the instruction cache
/// ("invalidate"). QEMU doesn't model caches, so forgetting this would work
/// there and then crash mysteriously on a real Raspberry Pi (MMU-8).
pub fn sync_instruction_cache(start: u64, length: u64) {
    for address in cache_lines(start, length) {
        // SAFETY: as above. "cvau": clean to the Point of Unification.
        unsafe { core::arch::asm!("dc cvau, {}", in(reg) address, options(nostack)) };
    }
    dsb_ish();
    // SAFETY: invalidating all instruction caches only costs refetching.
    unsafe { core::arch::asm!("ic iallu", options(nostack)) };
    dsb_ish();
    isb();
}
