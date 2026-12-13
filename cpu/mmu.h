/*
 * mmu.h — the MMU (Memory Management Unit) interface; see cpu/mmu.c
 */
#ifndef CPU_MMU_H
#define CPU_MMU_H

#include <stdint.h>

/* The user program's memory area: one 2 MiB block starting at __user_base (linker.ld). */
#define USER_MEMORY_SIZE (2UL * 1024 * 1024)

/* Kinds of region for mmu_add_region. */
#define MMU_DEVICE      0 /* device registers: no caching, accesses in order */
#define MMU_FRAMEBUFFER 1 /* a screen: normal memory, not cached */

/* Before mmu_init: also map this range, found at boot (a framebuffer, a PCI
 * device's registers), kernel-only, as whole 2 MiB blocks. */
void mmu_add_region(uint64_t base, uint64_t size, int kind);

/* Build the page tables and switch the MMU and caches on. */
void mmu_init(void);

/* Make freshly written instructions visible to the CPU (clean D-cache, invalidate I-cache). */
void sync_instruction_cache(const void *start, uint64_t length);

/* Write cached data in this range back to RAM and drop it from the cache, so
 * another device (the Pi's GPU) and the CPU see the same bytes. */
void cache_clean_invalidate(const void *start, uint64_t length);

#endif /* CPU_MMU_H */
