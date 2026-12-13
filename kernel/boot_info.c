/*
 * boot_info.c — reading the record the EFI loader left for us (PRD 0009 PAR-3)
 *
 * cpu/boot.S passes on whatever was in register x0 when the kernel started.
 * Started through the EFI loader (Parallels, or QEMU with UEFI firmware),
 * that's the address of a boot info record (efi/boot_info.h). Started any
 * other way, it's something else: a device tree's address, or 0.
 *
 * So we trust x0 only if it's exactly the page below the kernel, and the
 * record there has the right magic and version. Then we copy the record into
 * the kernel's own memory: once the MMU is on, that page isn't mapped.
 *
 * Read next: drivers/framebuffer.c, which takes the screen from the record.
 */
#include <stdint.h>

#include "kernel/kernel.h"
#include "efi/boot_info.h"
#include "lib/string.h"

extern char __kernel_start[]; /* from linker.ld */

static struct boot_info record; /* our copy */
static int record_found;

void boot_info_read(uint64_t address)
{
    uint64_t expected = (uint64_t)__kernel_start - BOOT_INFO_BELOW_KERNEL;
    if (address != expected) {
        return; /* not started by our loader: don't even look */
    }
    const struct boot_info *found = (const struct boot_info *)address;
    if (memcmp(found->magic, BOOT_INFO_MAGIC, BOOT_INFO_MAGIC_LENGTH) != 0 ||
        found->version != BOOT_INFO_VERSION) {
        return;
    }
    memcpy(&record, found, sizeof(record));
    record_found = 1;
}

const struct boot_info *boot_info(void)
{
    return record_found ? &record : 0;
}
