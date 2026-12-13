/*
 * mailbox.c — sending messages to the Raspberry Pi's GPU (PRD 0009 SCR-1)
 *
 * On a Pi, the GPU (VideoCore) runs its own firmware, and owns things the
 * ARM cores can't set up alone, like the HDMI output. To ask it something,
 * we write a "property message" into RAM and post the message's address in
 * the mailbox, a small hardware letterbox between the two processors:
 *
 *   ARM:  write message in RAM -> clean caches -> post its address   (send)
 *   GPU:  reads the message, does the work, writes the answers into it
 *   ARM:  sees the same address come back -> invalidate caches -> read
 *
 * A message is a list of 32-bit words: its size, a request code, then
 * "tags" (one per question: tag id, size of its value space, a code, the
 * values), and a 0 at the end. drivers/framebuffer.c builds one.
 *
 * Why the cache work: our CPU may hold the message in its data cache, but
 * the GPU reads RAM directly. So before posting, we "clean" (write the cache
 * back to RAM); after the answer, we "invalidate" (drop our cached copy, so
 * the next read fetches the GPU's answer from RAM).
 *
 * Read next: drivers/framebuffer.c.
 * Reference: github.com/raspberrypi/firmware/wiki ("Mailboxes", "Mailbox property interface").
 */
#include <stdint.h>

#include "drivers/mailbox.h"
#include "board/board.h"
#include "cpu/cpu.h"
#include "cpu/mmu.h"

/* Mailbox registers, from BOARD_MAILBOX_BASE. */
#define MAILBOX_READ   0x00       /* read: the oldest answer waiting for us */
#define MAILBOX_STATUS 0x18       /* status flags of our incoming mailbox */
#define MAILBOX_WRITE  0x20       /* write: post a message to the GPU */
#define STATUS_FULL    (1u << 31) /* can't post: the GPU's mailbox is full */
#define STATUS_EMPTY   (1u << 30) /* nothing to read */

/* Messages are 16-byte aligned, so an address's low 4 bits are free: they
 * carry the channel number. Channel 8: "property tags, ARM to VideoCore". */
#define CHANNEL_PROPERTY 8

#define MAILBOX_ERROR 0x80000001u /* the reply code for "couldn't parse the request" */

static volatile uint32_t *mailbox_register(uint64_t offset)
{
    return (volatile uint32_t *)(BOARD_MAILBOX_BASE + offset);
}

/* Has a second passed since `start` (a system counter value)? */
static int timed_out(uint64_t start)
{
    return read_sysreg(cntpct_el0) - start > read_sysreg(cntfrq_el0);
}

int mailbox_call(uint32_t *message)
{
    /* The GPU sees our RAM at the same addresses (below 1 GiB). */
    uint32_t letter = (uint32_t)(uint64_t)message | CHANNEL_PROPERTY;
    uint64_t start = read_sysreg(cntpct_el0);

    cache_clean_invalidate(message, message[0]); /* the GPU must see what we wrote */

    while (*mailbox_register(MAILBOX_STATUS) & STATUS_FULL) {
        if (timed_out(start)) {
            return -1;
        }
    }
    *mailbox_register(MAILBOX_WRITE) = letter;

    /* Wait for our own letter to come back: that's the GPU saying "done". */
    for (;;) {
        while (*mailbox_register(MAILBOX_STATUS) & STATUS_EMPTY) {
            if (timed_out(start)) {
                return -1;
            }
        }
        if (*mailbox_register(MAILBOX_READ) == letter) {
            break;
        }
    }

    cache_clean_invalidate(message, message[0]); /* drop any stale copy: read the GPU's answer */
#ifdef KERNEL_TEST_NOSCREEN
    message[1] = MAILBOX_ERROR; /* test build (TST-17): pretend the GPU said no */
#endif
    return message[1] == MAILBOX_SUCCESS ? 0 : -1;
}
