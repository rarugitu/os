/*
 * handoff.S — leaving UEFI's world and jumping into the kernel
 *
 * While UEFI runs, the MMU and the caches are on. The kernel, however,
 * expects what QEMU and the Raspberry Pi give it: MMU off, caches off
 * (cpu/boot.S). Switching them off safely takes care, because with the
 * caches on, recent writes may exist only in the data cache:
 *
 *   1. Clean the loader's own code to memory (efi_clean_to_memory), so it
 *      can still run once the caches are bypassed.
 *   2. Clean the kernel and user blocks: the kernel we just copied there
 *      must reach real memory.
 *   3. Switch the MMU and caches off.
 *   4. Clean and invalidate those blocks again. The CPU may have fetched
 *      lines into the cache "speculatively" in the meantime; if they stayed,
 *      the kernel would see stale data once it turns the caches back on.
 *   5. Forget all cached instructions, and jump, with the boot info
 *      record's address in x0 (efi/boot_info.h).
 *
 * The same care, the other way round, is in cpu/mmu.c's sync_instruction_cache.
 *
 * Reference: Arm ARM, D7.5.9 "Data and unified caches"; Linux's arm64 EFI stub.
 */

.equ SCTLR_MMU_AND_CACHES, 0x1005  // SCTLR bits M (MMU), C (data cache), I (instruction cache)
.equ CURRENT_EL_EL2, 8             // CurrentEL's value at EL2 (the level sits in bits 3:2)

/* x9 = the smallest data cache line size in bytes, from CTR_EL0. */
.macro CACHE_LINE_SIZE
    mrs     x9, ctr_el0
    ubfx    x9, x9, #16, #4         // DminLine: log2 of the line size in 4-byte words
    mov     x10, #4
    lsl     x9, x10, x9
.endm

/* Do "dc \op" on every cache line from \start to \end (both registers are clobbered). */
.macro CACHE_RANGE op, start, end
    CACHE_LINE_SIZE
    sub     x10, x9, #1
    bic     \start, \start, x10     // round down to a whole line
1:  dc      \op, \start
    add     \start, \start, x9
    cmp     \start, \end
    b.lo    1b
    dsb     sy                      // wait until it's all done
.endm

    .section .text

/* efi_clean_to_memory(start, end): write any cached data in [start, end) back to memory. */
    .global efi_clean_to_memory
efi_clean_to_memory:
    CACHE_RANGE cvac, x0, x1        // "clean by address to the Point of Coherency"
    ret

/*
 * efi_handoff(entry, start, end, boot_info): never returns.
 *   x0 = the kernel's first instruction (KERNEL_BASE)
 *   x1, x2 = the memory range the kernel will use (boot info, kernel, user)
 *   x3 = the boot info record, for the kernel to find in x0
 */
    .global efi_handoff
efi_handoff:
    msr     daifset, #0xf           // mask all interrupts: the kernel expects them off
    mov     x19, x0
    mov     x20, x1
    mov     x21, x2
    mov     x22, x3

    CACHE_RANGE civac, x1, x2       // 2. clean (and invalidate) the kernel's memory

    mov     x11, #SCTLR_MMU_AND_CACHES
    mrs     x12, CurrentEL          // 3. which SCTLR? the one of the level we run at
    cmp     x12, #CURRENT_EL_EL2
    b.eq    1f
    mrs     x13, sctlr_el1
    bic     x13, x13, x11
    msr     sctlr_el1, x13
    b       2f
1:  mrs     x13, sctlr_el2
    bic     x13, x13, x11
    msr     sctlr_el2, x13
2:  isb                             // the MMU is off from here on

    mov     x1, x20                 // 4. drop anything fetched speculatively
    CACHE_RANGE civac, x1, x21
    ic      iallu                   // 5. forget all cached instructions
    dsb     sy
    isb
    mov     x0, x22                 // the kernel finds the boot info record in x0
    br      x19                     // into cpu/boot.S, as on every other board
