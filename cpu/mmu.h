/*
 * mmu.h — the MMU (Memory Management Unit) interface; see cpu/mmu.c
 */
#ifndef CPU_MMU_H
#define CPU_MMU_H

#include <stdint.h>

/* The user program's memory area: one 2 MiB block starting at __user_base (linker.ld). */
#define USER_MEMORY_SIZE (2UL * 1024 * 1024)

/* Build the page tables and switch the MMU and caches on. */
void mmu_init(void);

/* Make freshly written instructions visible to the CPU (clean D-cache, invalidate I-cache). */
void sync_instruction_cache(const void *start, uint64_t length);

#endif /* CPU_MMU_H */
