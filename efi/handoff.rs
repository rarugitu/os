//! handoff.rs — leaving UEFI's world and jumping into the kernel
//!
//! While UEFI runs, the MMU and the caches are on. The kernel, however,
//! expects what QEMU and the Raspberry Pi give it: MMU off, caches off
//! (cpu/boot.rs). Switching them off safely takes care, because with the
//! caches on, recent writes may exist only in the data cache:
//!
//!   1. Clean this very code to memory, so it can still run once the caches
//!      are bypassed. (Only this function runs after that point: no stack, no
//!      other code, so it is the only part of the loader that must be there.)
//!   2. Clean the kernel and user blocks: the kernel we just copied there
//!      must reach real memory.
//!   3. Switch the MMU and caches off.
//!   4. Clean and invalidate those blocks again. The CPU may have fetched
//!      lines into the cache "speculatively" in the meantime; if they stayed,
//!      the kernel would see stale data once it turns the caches back on.
//!   5. Forget all cached instructions, and jump, with the boot info record's
//!      address in x0 (efi/boot_info.rs).
//!
//! The same care, the other way round, is in cpu/mmu.rs's sync_instruction_cache.
//!
//! The assembly sits in `global_asm!`, as in cpu/boot.rs. One difference: the
//! UEFI target makes Windows-style (COFF) object files, not ELF ones, so the
//! section line has COFF's spelling: `.text$handoff` is a part of `.text`
//! (the linker sorts the parts after the `$`), and "xr" means executable and
//! readable.
//!
//! Read next: cpu/boot.rs, where the kernel starts.
//! Reference: Arm ARM, D7.5.9 "Data and unified caches"; Linux's arm64 EFI stub.

/// SCTLR bits M (MMU), C (data cache) and I (instruction cache).
const SCTLR_MMU_AND_CACHES: u64 = (1 << 0) | (1 << 2) | (1 << 12);
/// CurrentEL's value at EL2 (the level sits in bits 3:2).
const CURRENT_EL_EL2: u64 = 2 << 2;

unsafe extern "C" {
    /// Never returns. `entry` is the kernel's first instruction (KERNEL_BASE);
    /// `start` and `end` the memory the kernel will use (boot info, kernel,
    /// user); `boot_info` the record, for the kernel to find in x0.
    pub fn efi_handoff(entry: u64, start: u64, end: u64, boot_info: u64) -> !;
}

core::arch::global_asm!(
    // x9 = the smallest data cache line size in bytes, from CTR_EL0.
    ".macro CACHE_LINE_SIZE",
    "    mrs     x9, ctr_el0",
    "    ubfx    x9, x9, #16, #4", // DminLine: log2 of the line size in 4-byte words
    "    mov     x10, #4",
    "    lsl     x9, x10, x9",
    ".endm",
    // Do "dc \op" on every cache line from \start to \end (both registers are clobbered).
    ".macro CACHE_RANGE op, start, end",
    "    CACHE_LINE_SIZE",
    "    sub     x10, x9, #1",
    "    bic     \\start, \\start, x10", // round down to a whole line
    "1:  dc      \\op, \\start",
    "    add     \\start, \\start, x9",
    "    cmp     \\start, \\end",
    "    b.lo    1b",
    "    dsb     sy", // wait until it's all done
    ".endm",
    //
    ".section .text$handoff, \"xr\"",
    ".globl efi_handoff",
    ".p2align 2",
    "efi_handoff:",
    "    msr     daifset, #0xf", // mask all interrupts: the kernel expects them off
    "    mov     x19, x0",
    "    mov     x20, x1",
    "    mov     x21, x2",
    "    mov     x22, x3",
    "    adr     x1, efi_handoff", // 1. clean this code, from here to handoff_end
    "    adr     x2, handoff_end",
    "    CACHE_RANGE cvac, x1, x2", // "clean by address to the Point of Coherency"
    "    mov     x1, x20",
    "    CACHE_RANGE civac, x1, x21", // 2. clean (and invalidate) the kernel's memory
    //
    "    mov     x11, #{sctlr_bits}",
    "    mrs     x12, CurrentEL", // 3. which SCTLR? the one of the level we run at
    "    cmp     x12, #{el2}",
    "    b.eq    2f",
    "    mrs     x13, sctlr_el1",
    "    bic     x13, x13, x11",
    "    msr     sctlr_el1, x13",
    "    b       3f",
    "2:  mrs     x13, sctlr_el2",
    "    bic     x13, x13, x11",
    "    msr     sctlr_el2, x13",
    "3:  isb", // the MMU is off from here on
    //
    "    mov     x1, x20", // 4. drop anything fetched speculatively
    "    CACHE_RANGE civac, x1, x21",
    "    ic      iallu", // 5. forget all cached instructions
    "    dsb     sy",
    "    isb",
    "    mov     x0, x22", // the kernel finds the boot info record in x0
    "    br      x19",     // into cpu/boot.rs, as on every other board
    "handoff_end:",
    sctlr_bits = const SCTLR_MMU_AND_CACHES,
    el2 = const CURRENT_EL_EL2,
);
