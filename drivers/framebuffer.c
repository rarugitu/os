/*
 * framebuffer.c — where the screen's pixels go (PRD 0009 SCR-2, PAR-4)
 *
 * Two ways to get a framebuffer, chosen by the board header:
 *
 *   BOARD_SCREEN_FROM_MAILBOX (Raspberry Pi 4): ask the GPU firmware. First
 *     "how big is the monitor?", then one message that sets the size, 32
 *     bits per pixel and the colour order, allocates the buffer and asks for
 *     the line length ("pitch"). See drivers/mailbox.c for how messages go.
 *
 *   BOARD_SCREEN_FROM_BOOT_INFO (Parallels, QEMU started through UEFI): the
 *     EFI loader already asked the UEFI firmware (its Graphics Output
 *     Protocol) and wrote the answer into the boot info record.
 *
 * Either way the result is the same struct framebuffer, and from there on
 * drivers/screen.c doesn't care where it came from.
 *
 * Read next: drivers/screen.c.
 */
#include <stdint.h>

#include "drivers/framebuffer.h"
#include "board/board.h"
#include "kernel/kernel.h"

#define BITS_PER_PIXEL 32

#if defined(BOARD_SCREEN_FROM_MAILBOX)
#include "drivers/mailbox.h"

/* Property tags (the questions we ask the GPU firmware). */
#define TAG_GET_PHYSICAL_SIZE 0x00040003 /* the monitor's mode: width, height */
#define TAG_SET_PHYSICAL_SIZE 0x00048003 /* the size sent to the monitor */
#define TAG_SET_VIRTUAL_SIZE  0x00048004 /* the size of the buffer we draw into */
#define TAG_SET_DEPTH         0x00048005 /* bits per pixel */
#define TAG_SET_PIXEL_ORDER   0x00048006 /* 0: BGR, 1: RGB */
#define TAG_ALLOCATE_BUFFER   0x00040001 /* in: alignment; out: address, size */
#define TAG_GET_PITCH         0x00040008 /* bytes per line */
#define TAG_END               0

/* "RGB": a pixel's bytes in memory are red, green, blue, unused (byte 0 is
 * red). That's how QEMU's Pi emulation reads them; a real Pi is still to be
 * checked (PRD 0009 V4). */
#define PIXEL_ORDER_RGB 1

#define BUFFER_ALIGNMENT 4096        /* ask for a page-aligned framebuffer */
#define BUS_TO_ARM_MASK  0x3fffffffu /* GPU "bus" address to ARM address: drop the top 2 bits */
#define DEFAULT_WIDTH    1280        /* when the monitor reports no mode (D3) */
#define DEFAULT_HEIGHT   720

/* One message buffer, reused for both questions. 16-byte aligned, because
 * the mailbox uses the low 4 bits of its address for the channel number. */
#define MESSAGE_WORDS 36
static uint32_t message[MESSAGE_WORDS] __attribute__((aligned(16)));
static int length; /* words used so far */

/* Start a new message: two header words (size, filled in by send()), then tags. */
static void start_message(void)
{
    message[1] = MAILBOX_REQUEST;
    length = 2;
}

/* Add a tag with room for two values. Returns where its values are, so the
 * caller can read the answers there after the call. (Every tag gets room for
 * two values, even those that need one: more room is allowed, and simpler.) */
static int add_tag(uint32_t tag, uint32_t first, uint32_t second)
{
    message[length++] = tag;
    message[length++] = 2 * sizeof(uint32_t); /* bytes of room for values */
    message[length++] = 0;                    /* "request"; the answer sets bit 31 */
    message[length++] = first;
    message[length++] = second;
    return length - 2;
}

static int send(void)
{
    message[length++] = TAG_END;
    message[0] = (uint32_t)(length * sizeof(uint32_t));
    return mailbox_call(message);
}

int framebuffer_init(struct framebuffer *fb, const char **problem)
{
    /* Question 1: what mode did the firmware agree with the monitor? */
    start_message();
    int mode = add_tag(TAG_GET_PHYSICAL_SIZE, 0, 0);
    if (send() != 0) {
        *problem = "the GPU's mailbox didn't work";
        return -1;
    }
    uint32_t width = message[mode], height = message[mode + 1];
    if (width == 0 || height == 0) {
        width = DEFAULT_WIDTH; /* no monitor yet: pick a safe mode (D3) */
        height = DEFAULT_HEIGHT;
    }

    /* Question 2: set it all up in one go, and tell us where the buffer is. */
    start_message();
    int size = add_tag(TAG_SET_PHYSICAL_SIZE, width, height);
    add_tag(TAG_SET_VIRTUAL_SIZE, width, height);
    int depth = add_tag(TAG_SET_DEPTH, BITS_PER_PIXEL, 0);
    int order = add_tag(TAG_SET_PIXEL_ORDER, PIXEL_ORDER_RGB, 0);
    int buffer = add_tag(TAG_ALLOCATE_BUFFER, BUFFER_ALIGNMENT, 0);
    int pitch = add_tag(TAG_GET_PITCH, 0, 0);
    if (send() != 0 || message[depth] != BITS_PER_PIXEL || message[buffer] == 0) {
        *problem = "the GPU gave us no framebuffer";
        return -1;
    }

    fb->pixels = (uint32_t *)(uint64_t)(message[buffer] & BUS_TO_ARM_MASK);
    fb->size = message[buffer + 1];
    fb->width = message[size]; /* the firmware may have adjusted what we asked */
    fb->height = message[size + 1];
    fb->pixels_per_line = message[pitch] / sizeof(uint32_t);
    fb->red_in_low_byte = message[order] == PIXEL_ORDER_RGB;
    return 0;
}

#elif defined(BOARD_SCREEN_FROM_BOOT_INFO)
#include "efi/boot_info.h"

int framebuffer_init(struct framebuffer *fb, const char **problem)
{
    const struct boot_info *info = boot_info();
    if (!info) {
        *problem = 0; /* not started through the EFI loader: serial only, quietly (SCR-8) */
        return -1;
    }
    if (info->pixel_format != BOOT_INFO_PIXELS_RGBX &&
        info->pixel_format != BOOT_INFO_PIXELS_BGRX) {
        *problem = "the firmware has no framebuffer"; /* PAR-5 */
        return -1;
    }
    fb->pixels = (uint32_t *)info->framebuffer;
    fb->size = info->framebuffer_size;
    fb->width = info->width;
    fb->height = info->height;
    fb->pixels_per_line = info->pixels_per_line;
    fb->red_in_low_byte = info->pixel_format == BOOT_INFO_PIXELS_RGBX;
    return 0;
}

#else
/* A board with no way to get a screen: serial only. */
int framebuffer_init(struct framebuffer *fb, const char **problem)
{
    (void)fb;
    *problem = 0;
    return -1;
}
#endif
