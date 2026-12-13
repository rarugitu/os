/*
 * mailbox.h — talking to the Raspberry Pi's GPU firmware (PRD 0009 SCR-1)
 *
 * The ARM cores and the VideoCore GPU exchange messages through the
 * "mailbox". drivers/mailbox.c explains how; drivers/framebuffer.c uses it to
 * ask for a screen. Only built for BOARD=rpi4.
 */
#ifndef DRIVERS_MAILBOX_H
#define DRIVERS_MAILBOX_H

#include <stdint.h>

/* The message's first two words: its size in bytes, then the request code
 * (0), which the GPU replaces with MAILBOX_SUCCESS or an error. */
#define MAILBOX_REQUEST 0
#define MAILBOX_SUCCESS 0x80000000u

/* Send a property message (it must be 16-byte aligned) and wait for the GPU's
 * answer, written into the same message. Returns 0 on success, or -1 if the
 * GPU didn't answer within a second or reported an error. */
int mailbox_call(uint32_t *message);

#endif /* DRIVERS_MAILBOX_H */
