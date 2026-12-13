/*
 * uaccess.c — touching user memory safely
 *
 * When the shell makes a system call like "write these 20 bytes from
 * address A", A is just a number the program chose. It might point into
 * the kernel, at a device, or nowhere. If the kernel used it blindly, a
 * program could trick the kernel into reading or overwriting kernel memory
 * on its behalf, which would undo all of the MMU's protection.
 *
 * So the rule (CHK-3) is: the kernel never uses a pointer from user space
 * directly. Every one goes through user_range_ok(), and data is copied in
 * and out with copy_from_user() / copy_to_user(), which check first.
 *
 * Why is this our job and not the MMU's? The MMU stops EL0 from touching
 * kernel memory, but the kernel runs at EL1 and is allowed everywhere.
 * Newer CPUs (ARMv8.1) have a feature called PAN, "Privileged Access
 * Never", that helps here; our Cortex-A72 doesn't, so these checks are the
 * only guard. That's why every user-memory access lives in this one small
 * file: it's easy to review.
 *
 * Read next: kernel/syscall.c, which uses these functions.
 */
#include <stdbool.h>
#include <stdint.h>

#include "kernel/user.h"
#include "kernel/syscall_abi.h"
#include "cpu/mmu.h"
#include "lib/string.h"

extern char __user_base[]; /* start of user memory (linker.ld) */

bool user_range_ok(uint64_t address, uint64_t length)
{
    uint64_t start = (uint64_t)__user_base;
    uint64_t end = start + USER_MEMORY_SIZE;

    if (address < start || address > end) {
        return false; /* starts outside user memory */
    }
    /* Written as a subtraction on purpose: "address + length > end" could
     * overflow and wrap around to a small number, letting a huge length
     * through. "end - address" can't overflow, because address <= end. */
    if (length > end - address) {
        return false; /* runs past the end of user memory */
    }
    return true;
}

long copy_from_user(void *kernel_destination, uint64_t user_source, uint64_t length)
{
    if (!user_range_ok(user_source, length)) {
        return ERROR_FAULT;
    }
    memcpy(kernel_destination, (const void *)user_source, length);
    return 0;
}

long copy_to_user(uint64_t user_destination, const void *kernel_source, uint64_t length)
{
    if (!user_range_ok(user_destination, length)) {
        return ERROR_FAULT;
    }
    memcpy((void *)user_destination, kernel_source, length);
    return 0;
}
