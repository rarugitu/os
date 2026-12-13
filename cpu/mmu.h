/*
 * mmu.h — the MMU (Memory Management Unit) interface; see cpu/mmu.c
 */
#ifndef CPU_MMU_H
#define CPU_MMU_H

#include <stdint.h>

/* The user program's memory area: one 2 MiB block starting at __user_base (linker.ld). */
#define USER_MEMORY_SIZE (2UL * 1024 * 1024)

/* Build the page tables and switch the MMU and caches on. The screen's
 * framebuffer, if there is one (size not 0), is mapped too, uncached. */
void mmu_init(uint64_t framebuffer_base, uint64_t framebuffer_size);

/* Make freshly written instructions visible to the CPU (clean D-cache, invalidate I-cache). */
void sync_instruction_cache(const void *start, uint64_t length);

/* Write cached data in this range back to RAM and drop it from the cache, so
 * another device (the Pi's GPU) and the CPU see the same bytes. */
void cache_clean_invalidate(const void *start, uint64_t length);

#endif /* CPU_MMU_H */
