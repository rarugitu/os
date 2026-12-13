/*
 * mmu.c — page tables and turning on the MMU (Memory Management Unit)
 *
 * With the MMU off (M1, M2), every address the CPU uses goes straight to
 * memory, and any code can read or write anything. With the MMU on, every
 * access is first looked up in "page tables" that we write. They say, for
 * each piece of memory:
 *   - which physical address it is (Heniek maps every address to itself:
 *     an "identity map", so turning the MMU on changes no addresses),
 *   - who may use it: the kernel only (EL1), or the user program too (EL0),
 *   - what may be done with it: read, write, execute.
 * An access the tables forbid doesn't happen. Instead the CPU raises an
 * exception, and the kernel decides what to do. That's the whole basis of
 * kernel/user isolation (PRD 0005).
 *
 * Heniek's memory map once the MMU is on:
 *
 *   devices     2 MiB blocks     EL1 only, never executable (the UART, ...)
 *   kernel      one 2 MiB block, split into 4 KiB pages:
 *                 code + constants   EL1 read-only + executable
 *                 data, bss, stack   EL1 read/write, never executable
 *                 DMA pages          the same, but not cached: memory a device
 *                                    (the USB controller) reads and writes too
 *                 guard page         not mapped: a stack overflow faults
 *                 everything else    not mapped
 *   user        one 2 MiB block  EL0 + EL1 read/write, EL0-executable,
 *                                never executable by the kernel (PXN)
 *   regions     2 MiB blocks     found at boot (mmu_add_region): the screen's
 *                                framebuffer (not cached, PRD 0009) and the
 *                                USB controller's registers (device, PRD 0010).
 *                                EL1 only, never executable
 *   anything else: not mapped -> any access faults
 *
 * How the CPU finds a translation (4 KiB granule, 48-bit addresses):
 *
 *   address bits:   [47:39]        [38:30]        [29:21]        [20:12]      [11:0]
 *                   level-0 index  level-1 index  level-2 index  level-3 index offset
 *                       |              |              |              |
 *   TTBR0_EL1 --> level 0 ------> level 1 ------> level 2 ------> level 3 --> 4 KiB page
 *                 512 x 512 GiB   512 x 1 GiB     512 x 2 MiB     512 x 4 KiB
 *
 * A level-2 entry can point to a level-3 table, or describe a whole 2 MiB
 * "block" directly (fewer tables). We use blocks everywhere except the
 * kernel's block, where we need per-page permissions. (Until M6 we used 39-bit
 * addresses, starting at level 1. But under UEFI, QEMU puts the USB
 * controller at 512 GiB, just past that range, so now the walk starts at level 0.)
 *
 * Example: the user program's first byte on QEMU, 0x4020_0000:
 *   bits [47:39] = 0   -> level-0 entry 0 (the first 512 GiB)
 *   bits [38:30] = 1   -> level-1 entry 1 (the GiB from 0x4000_0000)
 *   bits [29:21] = 1   -> level-2 entry 1: a 2 MiB block, EL0 read/write
 *   bits [20:0]  = 0   -> offset 0 inside that block
 *
 * Read next: kernel/user_loader.c, which puts the shell into the user block.
 * Reference: Arm ARM, D8 "The AArch64 Virtual Memory System Architecture".
 */
#include <stdint.h>

#include "cpu/cpu.h"
#include "cpu/mmu.h"
#include "board/board.h"
#include "kernel/kernel.h"

#define PAGE_SIZE         4096UL
#define BLOCK_SIZE        (2UL * 1024 * 1024)        /* 2 MiB, one level-2 entry */
#define LEVEL0_SHIFT      39                         /* 512 GiB, one level-0 entry */
#define LEVEL1_SHIFT      30                         /* 1 GiB, one level-1 entry */
#define ENTRIES_PER_TABLE 512

/* ---- Bits of a page-table entry ("descriptor") ---------------------- */
#define DESC_VALID       (1UL << 0)  /* the entry is in use */
#define DESC_TABLE       (3UL << 0)  /* levels 1-2: points to a next-level table */
#define DESC_BLOCK       (1UL << 0)  /* level 2: maps a whole 2 MiB block */
#define DESC_PAGE        (3UL << 0)  /* level 3: maps one 4 KiB page */
#define DESC_ATTR_DEVICE (0UL << 2)  /* memory type: MAIR slot 0 (device) */
#define DESC_ATTR_NORMAL (1UL << 2)  /* memory type: MAIR slot 1 (normal RAM) */
#define DESC_ATTR_UNCACHED (2UL << 2) /* memory type: MAIR slot 2 (normal, not cached) */
#define DESC_AP_KERNEL_RW (0UL << 6) /* access: EL1 read/write, EL0 nothing */
#define DESC_AP_ALL_RW   (1UL << 6)  /* access: EL1 and EL0 read/write */
#define DESC_AP_KERNEL_RO (2UL << 6) /* access: EL1 read-only, EL0 nothing */
#define DESC_INNER_SHAREABLE (3UL << 8) /* RAM shared coherently between cores */
#define DESC_ACCESS_FLAG (1UL << 10) /* "has been accessed": must be set, or the first access faults */
#define DESC_PXN         (1UL << 53) /* Privileged eXecute Never: EL1 can't run code here */
#define DESC_UXN         (1UL << 54) /* User eXecute Never: EL0 can't run code here */

/* Bits 47:12 of a table entry hold the next table's address. */
#define DESC_ADDRESS_MASK 0x0000fffffffff000UL

/* The complete entries we use, built from the bits above. */
#define KERNEL_CODE   (DESC_PAGE | DESC_ATTR_NORMAL | DESC_INNER_SHAREABLE | DESC_ACCESS_FLAG | \
                       DESC_AP_KERNEL_RO | DESC_UXN)
#define KERNEL_DATA   (DESC_PAGE | DESC_ATTR_NORMAL | DESC_INNER_SHAREABLE | DESC_ACCESS_FLAG | \
                       DESC_AP_KERNEL_RW | DESC_UXN | DESC_PXN)
#define KERNEL_DMA    (DESC_PAGE | DESC_ATTR_UNCACHED | DESC_ACCESS_FLAG | DESC_AP_KERNEL_RW | \
                       DESC_UXN | DESC_PXN)
#define USER_MEMORY   (DESC_BLOCK | DESC_ATTR_NORMAL | DESC_INNER_SHAREABLE | DESC_ACCESS_FLAG | \
                       DESC_AP_ALL_RW | DESC_PXN)
#define DEVICE_MEMORY (DESC_BLOCK | DESC_ATTR_DEVICE | DESC_ACCESS_FLAG | DESC_AP_KERNEL_RW | \
                       DESC_UXN | DESC_PXN)
#define FRAMEBUFFER_MEMORY (DESC_BLOCK | DESC_ATTR_UNCACHED | DESC_ACCESS_FLAG | DESC_AP_KERNEL_RW | \
                            DESC_UXN | DESC_PXN)

/* ---- System register values ----------------------------------------- */

/* MAIR_EL1 (Memory Attribute Indirection Register): 8 slots of memory
 * types that entries refer to by number (DESC_ATTR_*).
 *   slot 0 = 0x04 "Device-nGnRE": no caching, no merging or reordering of
 *            accesses: what device registers need.
 *   slot 1 = 0xff "Normal, write-back cacheable": ordinary fast RAM.
 *   slot 2 = 0x44 "Normal, non-cacheable": for the screen's framebuffer
 *            (PRD 0009 SCR-3). Writes go straight to memory, where the GPU
 *            reads them, but the CPU may still merge neighbouring writes
 *            into bigger ones ("write combining"), which keeps drawing fast. */
#define MAIR_DEVICE_nGnRE 0x04UL
#define MAIR_NORMAL_WB    0xffUL
#define MAIR_NORMAL_NC    0x44UL
#define MAIR_VALUE        ((MAIR_NORMAL_NC << 16) | (MAIR_NORMAL_WB << 8) | (MAIR_DEVICE_nGnRE << 0))

/* TCR_EL1 (Translation Control Register): the shape of our tables. */
#define TCR_T0SZ_48_BITS  (16UL << 0)  /* addresses are 64 - 16 = 48 bits: walks start at level 0 */
#define TCR_IRGN0_WB      (1UL << 8)   /* table walks use the inner cache... */
#define TCR_ORGN0_WB      (1UL << 10)  /* ...and the outer cache */
#define TCR_SH0_INNER     (3UL << 12)  /* tables are inner-shareable */
#define TCR_TG0_4K        (0UL << 14)  /* 4 KiB pages */
#define TCR_EPD1_DISABLE  (1UL << 23)  /* no TTBR1 (high-address) tables: walks there fault */
#define TCR_IPS_SHIFT     32           /* physical address size, copied from the CPU's ID register */

/* SCTLR_EL1 bits we turn on. */
#define SCTLR_M (1UL << 0)  /* MMU on */
#define SCTLR_C (1UL << 2)  /* data cache on */
#define SCTLR_I (1UL << 12) /* instruction cache on */

/* ---- The tables themselves ------------------------------------------ */

/* Tables must be 4 KiB aligned. They live in .bss, so they start zeroed:
 * an all-zero entry is "not valid", i.e. nothing is mapped yet. Ten is
 * enough: one level-0, two level-1 (one per 512 GiB we use), up to six
 * level-2 (one per GiB we use), one level-3. */
#define MAX_TABLES 10
static uint64_t tables[MAX_TABLES][ENTRIES_PER_TABLE] __attribute__((aligned(PAGE_SIZE)));
static int tables_used;

/* Addresses from linker.ld. */
extern char __kernel_start[], __readonly_end[], __data_start[], __stack_guard_page[];
extern char __kernel_stack_bottom[], __kernel_stack_top[], __kernel_end[], __user_base[];
extern char __dma_start[], __dma_end[];

/* Regions found at boot, mapped by mmu_init (mmu_add_region). */
#define MAX_REGIONS 6 /* framebuffer, PCIe controller and window, USB, the GIC, spare */
static struct {
    uint64_t base, size;
    int kind; /* MMU_DEVICE or MMU_FRAMEBUFFER */
} regions[MAX_REGIONS];
static int region_count;

static uint64_t *allocate_table(void)
{
    if (tables_used == MAX_TABLES) {
        panic("mmu: out of page tables");
    }
    return tables[tables_used++];
}

/* The next-level table that entry "index" of "table" points to, created on first use. */
static uint64_t *next_table(uint64_t *table, uint64_t index)
{
    uint64_t *entry = &table[index % ENTRIES_PER_TABLE];
    if (!(*entry & DESC_VALID)) {
        *entry = (uint64_t)allocate_table() | DESC_TABLE;
    }
    return (uint64_t *)(*entry & DESC_ADDRESS_MASK);
}

/* The level-2 table responsible for "address": level 0 -> level 1 -> level 2. */
static uint64_t *level2_table_for(uint64_t *level0, uint64_t address)
{
    uint64_t *level1 = next_table(level0, address >> LEVEL0_SHIFT);
    return next_table(level1, address >> LEVEL1_SHIFT);
}

/* Map "size" bytes from "address" (both multiples of 2 MiB) as 2 MiB blocks. */
static void map_blocks(uint64_t *level0, uint64_t address, uint64_t size, uint64_t attributes)
{
    for (uint64_t a = address; a < address + size; a += BLOCK_SIZE) {
        uint64_t *level2 = level2_table_for(level0, a);
        level2[(a / BLOCK_SIZE) % ENTRIES_PER_TABLE] = a | attributes;
    }
}

/* Decide what a 4 KiB page inside the kernel's block should be (MMU-6, MMU-7). */
static uint64_t kernel_page_attributes(uint64_t page)
{
    if (page >= (uint64_t)__kernel_start && page < (uint64_t)__readonly_end) {
        return KERNEL_CODE; /* code and constants: read-only, executable */
    }
    if (page >= (uint64_t)__dma_start && page < (uint64_t)__dma_end) {
        return KERNEL_DMA; /* shared with the USB controller: not cached (PRD 0010) */
    }
    if (page >= (uint64_t)__data_start && page < (uint64_t)__stack_guard_page) {
        return KERNEL_DATA; /* variables, page tables, panic stack */
    }
    if (page >= (uint64_t)__kernel_stack_bottom && page < (uint64_t)__kernel_stack_top) {
        return KERNEL_DATA; /* the kernel stack */
    }
    return 0; /* not mapped: the guard page, and the unused rest of the block */
}

/* Map the kernel's 2 MiB block page by page, through a level-3 table. */
static void map_kernel(uint64_t *level0)
{
    uint64_t block = (uint64_t)__kernel_start & ~(BLOCK_SIZE - 1);
    if ((uint64_t)__kernel_end > block + BLOCK_SIZE) {
        panic("mmu: the kernel doesn't fit in one 2 MiB block");
    }
    uint64_t *level3 = allocate_table();
    for (int i = 0; i < ENTRIES_PER_TABLE; i++) {
        uint64_t page = block + (uint64_t)i * PAGE_SIZE;
        uint64_t attributes = kernel_page_attributes(page);
        level3[i] = attributes ? (page | attributes) : 0;
    }
    uint64_t *level2 = level2_table_for(level0, block);
    level2[(block / BLOCK_SIZE) % ENTRIES_PER_TABLE] = (uint64_t)level3 | DESC_TABLE;
}

void mmu_add_region(uint64_t base, uint64_t size, int kind)
{
    if (region_count == MAX_REGIONS) {
        panic("mmu: too many regions");
    }
    regions[region_count].base = base;
    regions[region_count].size = size;
    regions[region_count].kind = kind;
    region_count++;
}

/* Map a region as whole 2 MiB blocks around it. A block has one memory type
 * and one set of permissions, so it may only be shared with a region of the
 * same kind (two devices in one block, say), never with the kernel or the shell. */
static void map_region(uint64_t *level0, uint64_t base, uint64_t size, int kind)
{
    uint64_t attributes = kind == MMU_FRAMEBUFFER ? FRAMEBUFFER_MEMORY : DEVICE_MEMORY;
    uint64_t first = base & ~(BLOCK_SIZE - 1);
    uint64_t end = (base + size + BLOCK_SIZE - 1) & ~(BLOCK_SIZE - 1);
    for (uint64_t a = first; a < end; a += BLOCK_SIZE) {
        uint64_t *entry = &level2_table_for(level0, a)[(a / BLOCK_SIZE) % ENTRIES_PER_TABLE];
        if ((*entry & DESC_VALID) && *entry != (a | attributes)) {
            panic("mmu: the region at %lx overlaps memory that's already mapped", base);
        }
        *entry = a | attributes;
    }
}

/* Load the tables into the CPU and switch the MMU and caches on (MMU-5). */
static void enable_mmu(uint64_t *level0)
{
    /* The CPU's maximum physical address size (ID_AA64MMFR0_EL1.PARange). */
    uint64_t physical_address_size = read_sysreg(id_aa64mmfr0_el1) & 0xf;

    write_sysreg(mair_el1, MAIR_VALUE);
    write_sysreg(tcr_el1, TCR_T0SZ_48_BITS | TCR_IRGN0_WB | TCR_ORGN0_WB | TCR_SH0_INNER |
                              TCR_TG0_4K | TCR_EPD1_DISABLE |
                              (physical_address_size << TCR_IPS_SHIFT));
    write_sysreg(ttbr0_el1, level0); /* "Translation Table Base Register 0" */
    isb();

    /* Forget any old translations the CPU might have cached (the TLB,
     * "Translation Lookaside Buffer"), and any stale instructions. */
    __asm__ volatile("tlbi vmalle1" ::: "memory");
    __asm__ volatile("ic iallu" ::: "memory");
    dsb_ish();
    isb();

    /* The moment of truth. Because every address maps to itself, the next
     * instruction is found at the same address as before. */
    write_sysreg(sctlr_el1, read_sysreg(sctlr_el1) | SCTLR_M | SCTLR_C | SCTLR_I);
    isb();
}

void mmu_init(void)
{
    uint64_t *level0 = allocate_table();

    map_blocks(level0, BOARD_DEVICE_BASE, BOARD_DEVICE_SIZE, DEVICE_MEMORY);
    map_kernel(level0);
    map_blocks(level0, (uint64_t)__user_base, USER_MEMORY_SIZE, USER_MEMORY);
    for (int i = 0; i < region_count; i++) {
        map_region(level0, regions[i].base, regions[i].size, regions[i].kind);
    }

    /* Make sure the table writes have reached memory before the MMU reads them. */
    dsb_ish();
    enable_mmu(level0);
}

/* The smallest data cache line, in bytes. CTR_EL0 (Cache Type Register)
 * bits 19:16 hold its log2, counted in 4-byte words. */
static uint64_t data_cache_line(void)
{
    return 4UL << ((read_sysreg(ctr_el0) >> 16) & 0xf);
}

/*
 * Before another device (the Pi's GPU) reads memory we wrote, push our writes
 * out of the data cache ("clean"); after it wrote memory we want to read,
 * throw away our old cached copy ("invalidate"). "dc civac" does both, line
 * by line, all the way to RAM ("the Point of Coherency").
 */
void cache_clean_invalidate(const void *start, uint64_t length)
{
    uint64_t line = data_cache_line();
    uint64_t address = (uint64_t)start & ~(line - 1);

    for (; address < (uint64_t)start + length; address += line) {
        __asm__ volatile("dc civac, %0" : : "r"(address) : "memory");
    }
    dsb_ish();
}

/*
 * After writing instructions into memory (copying the shell), the CPU's
 * instruction cache may still hold whatever was there before. Push the new
 * bytes out of the data cache ("clean"), then throw away the instruction
 * cache ("invalidate"). QEMU doesn't model caches, so forgetting this
 * would work there and then crash mysteriously on a real Raspberry Pi
 * (MMU-8).
 */
void sync_instruction_cache(const void *start, uint64_t length)
{
    uint64_t line = data_cache_line();
    uint64_t address = (uint64_t)start & ~(line - 1);

    for (; address < (uint64_t)start + length; address += line) {
        __asm__ volatile("dc cvau, %0" : : "r"(address) : "memory"); /* clean to the Point of Unification */
    }
    dsb_ish();
    __asm__ volatile("ic iallu" ::: "memory"); /* invalidate all instruction caches */
    dsb_ish();
    isb();
}
