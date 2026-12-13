/*
 * hid.c — from USB reports to keys and pointer moves (PRD 0010 HID-1 to HID-7)
 *
 * A keyboard in "boot protocol" sends an 8-byte report whenever a key goes
 * down or up. It lists what's held right now, not what changed:
 *
 *   byte 0     modifiers: bit 0/4 Ctrl, bit 1/5 Shift (left/right), ...
 *   byte 1     reserved
 *   bytes 2-7  up to six keys held, as "usage" numbers: 0x04 = A, 0x05 = B,
 *              ..., 0x28 = Enter. Not ASCII: a key's position, not its letter.
 *
 * So a key was just pressed if it's in this report but wasn't in the last one.
 * We turn it into the bytes a serial terminal would send (US layout, D2):
 * letters, digits, symbols, Enter as '\r', Backspace as 0x7f, arrows as the
 * escape sequences ESC [ A to D. Held keys repeat after half a second (HID-2).
 *
 * A mouse's boot report is 3 bytes: buttons, then how far it moved in X and Y
 * (signed). A tablet (QEMU's pointer) says where the pointer IS instead, as X
 * and Y from 0 to some maximum. Pointers without the boot protocol come with
 * a "report descriptor", a little program in bytes that describes each field
 * of their reports: we look for X, Y and the buttons, and whether X and Y are
 * absolute (where it is) or relative (how far it moved). Parallels' pointer
 * has one interface of each kind and uses either, so we listen to both.
 *
 * Read next: drivers/screen.c (the pointer is drawn there), kernel/console.c.
 * Reference: USB HID 1.11 (appendix B: boot protocol; section 6.2.2: report
 *            descriptors) and the HID Usage Tables (chapter 10: keyboard).
 */
#include <stdint.h>

#include "drivers/hid.h"
#include "drivers/screen.h"
#include "cpu/cpu.h"
#include "kernel/kernel.h"
#include "lib/string.h"

/* ---- Keyboard ---------------------------------------------------------- */
#define USAGE_A          0x04
#define USAGE_LAST_PLAIN 0x38 /* '/': the last key in the tables below */
#define USAGE_CAPS_LOCK  0x39
#define USAGE_RIGHT      0x4f /* then left, down, up */
#define USAGE_UP         0x52
#define MODIFIER_CTRL    0x11 /* left or right */
#define MODIFIER_SHIFT   0x22
#define KEYS_IN_REPORT   6
#define CTRL_MASK        0x1f /* Ctrl+A = 1, ..., Ctrl+Z = 26 */
#define ESCAPE           0x1b
#define REPEAT_DELAY_MS  500  /* HID-2 */
#define REPEAT_EVERY_MS  33   /* about 30 a second */
#define QUEUE_SIZE       32

/* What each key from A (0x04) to / (0x38) types, without and with Shift. */
static const char plain[] = "abcdefghijklmnopqrstuvwxyz1234567890\r\x1b\x7f\t -=[]\\#;'`,./";
static const char shifted[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZ!@#$%^&*()\r\x1b\x7f\t _+{}|~:\"~<>?";
static const char arrows[] = "CDBA"; /* right, left, down, up: ESC [ C ... */

static char queue[QUEUE_SIZE]; /* typed characters waiting for the console */
static unsigned int queue_head, queue_tail;
static uint8_t held[KEYS_IN_REPORT], modifiers;
static int caps_lock;
static uint8_t repeat_key;
static uint64_t repeat_at;

/* ---- Pointer ----------------------------------------------------------- */
#define DEFAULT_WIDTH  1024 /* the pointer's range when there's no screen */
#define DEFAULT_HEIGHT 768
#define BUTTONS_MASK   0x7

static struct hid_pointer pointer;
static int pointers; /* mice and tablets attached */

static uint64_t milliseconds_from_now(uint64_t ms)
{
    return read_sysreg(cntpct_el0) + read_sysreg(cntfrq_el0) * ms / 1000;
}

static void push(char c)
{
    if (queue_tail - queue_head < QUEUE_SIZE) {
        queue[queue_tail++ % QUEUE_SIZE] = c;
    }
}

/* One key went down: queue what it types. */
static void press(uint8_t usage)
{
    if (usage == USAGE_CAPS_LOCK) {
        caps_lock = !caps_lock;
    } else if (usage >= USAGE_RIGHT && usage <= USAGE_UP) {
        push(ESCAPE);
        push('[');
        push(arrows[usage - USAGE_RIGHT]);
    } else if (usage >= USAGE_A && usage <= USAGE_LAST_PLAIN) {
        int shift = (modifiers & MODIFIER_SHIFT) != 0;
        if (caps_lock && usage < USAGE_A + 26) {
            shift = !shift; /* Caps Lock only affects letters */
        }
        char c = (shift ? shifted : plain)[usage - USAGE_A];
        if ((modifiers & MODIFIER_CTRL) && c >= 'a' && c <= 'z') {
            c &= CTRL_MASK; /* Ctrl+C = 3, the "interrupt" the shell knows */
        }
        push(c);
    }
}

static void keyboard_report(const uint8_t *report, int length)
{
    if (length < 2 + KEYS_IN_REPORT) {
        return;
    }
    modifiers = report[0];
    const uint8_t *keys = &report[2];
    int repeat_still_held = 0;
    for (int i = 0; i < KEYS_IN_REPORT; i++) {
        if (keys[i] == 0) {
            continue;
        }
        int was_held = 0;
        for (int j = 0; j < KEYS_IN_REPORT; j++) {
            was_held |= held[j] == keys[i];
        }
        if (!was_held) {
            press(keys[i]);
            repeat_key = keys[i];
            repeat_at = milliseconds_from_now(REPEAT_DELAY_MS);
            repeat_still_held = 1;
        }
        repeat_still_held |= keys[i] == repeat_key;
    }
    if (!repeat_still_held) {
        repeat_key = 0; /* released: stop repeating */
    }
    memcpy(held, keys, KEYS_IN_REPORT);
}

int hid_getc(void)
{
    if (repeat_key && queue_head == queue_tail && read_sysreg(cntpct_el0) > repeat_at) {
        press(repeat_key);
        repeat_at = milliseconds_from_now(REPEAT_EVERY_MS);
    }
    if (queue_head == queue_tail) {
        return -1;
    }
    return (unsigned char)queue[queue_head++ % QUEUE_SIZE];
}

int hid_key_waiting(void)
{
    return queue_head != queue_tail;
}

/* ---- Pointer ----------------------------------------------------------- */
static void pointer_area(int *width, int *height)
{
    struct screen_size screen = screen_size();
    *width = screen.width ? (int)screen.width : DEFAULT_WIDTH;
    *height = screen.height ? (int)screen.height : DEFAULT_HEIGHT;
}

static void move_pointer(int x, int y, uint32_t buttons)
{
    int width, height;
    pointer_area(&width, &height);
    pointer.x = x < 0 ? 0 : x >= width ? width - 1 : x;
    pointer.y = y < 0 ? 0 : y >= height ? height - 1 : y;
    pointer.buttons = buttons & BUTTONS_MASK;
    screen_pointer(pointer.x, pointer.y, 1);
}

/* Read `size` bits starting at bit `offset` of a report (little-endian). */
static uint32_t bits(const uint8_t *report, int length, int offset, int size)
{
    uint32_t value = 0;
    for (int bit = 0; bit < size && bit < 32; bit++) {
        int at = offset + bit;
        if (at / 8 < length && (report[at / 8] >> (at % 8)) & 1) {
            value |= 1u << bit;
        }
    }
    return value;
}

/* A field's value as a signed number: its top bit is the sign. */
static int32_t signed_bits(const uint8_t *report, int length, const struct hid_field *field)
{
    uint32_t value = bits(report, length, field->offset, field->size);
    if (field->size > 0 && field->size < 32 && (value >> (field->size - 1)) & 1) {
        value |= ~0u << field->size; /* negative: fill the bits above with ones */
    }
    return (int32_t)value;
}

/* A report from a pointer described by a report descriptor (HID-7). */
static void pointer_report(const struct hid_layout *layout, const uint8_t *report, int length)
{
    if (layout->report_id && (length < 1 || report[0] != layout->report_id)) {
        return; /* some other report this interface sends */
    }
    uint32_t buttons = 0;
    for (int i = 0; i < 3; i++) {
        if (layout->buttons[i].size && bits(report, length, layout->buttons[i].offset, 1)) {
            buttons |= 1u << i;
        }
    }
    if (layout->relative) {
        move_pointer(pointer.x + signed_bits(report, length, &layout->x),
                     pointer.y + signed_bits(report, length, &layout->y), buttons);
        return;
    }
    /* Scale 0..maximum to 0..width-1 (64-bit maths: no overflow). */
    int width, height;
    pointer_area(&width, &height);
    uint64_t x = bits(report, length, layout->x.offset, layout->x.size);
    uint64_t y = bits(report, length, layout->y.offset, layout->y.size);
    move_pointer((int)(x * (uint64_t)width / (layout->x.maximum + 1)),
                 (int)(y * (uint64_t)height / (layout->y.maximum + 1)), buttons);
}

void hid_report(int kind, const struct hid_layout *layout, const uint8_t *report, int length)
{
    if (kind == HID_KEYBOARD) {
        keyboard_report(report, length);
    } else if (kind == HID_MOUSE && length >= 3) {
        int dx = (int8_t)report[1], dy = (int8_t)report[2];
        move_pointer(pointer.x + dx, pointer.y + dy, report[0]);
    } else if (kind == HID_POINTER) {
        pointer_report(layout, report, length);
    }
}

void hid_attach(int kind)
{
    if (kind == HID_KEYBOARD) {
        return; /* nothing to set up: its characters just go into the queue */
    }
    if (pointers++ == 0) {
        int width, height;
        pointer_area(&width, &height);
        pointer.present = 1;
        move_pointer(width / 2, height / 2, 0); /* start in the middle (HID-3) */
    }
}

void hid_detach(int kind)
{
    if (kind == HID_KEYBOARD) {
        repeat_key = 0;
        memset(held, 0, sizeof(held));
    } else if (--pointers == 0) {
        pointer.present = 0;
        screen_pointer(0, 0, 0);
    }
}

void hid_pointer(struct hid_pointer *state)
{
    *state = pointer;
}

/* ---- Report descriptors (HID-7) -------------------------------------------
 * A report descriptor is a list of "items": one prefix byte (tag, type, and
 * how many data bytes follow: 0, 1, 2 or 4), then the data. Three types:
 *   global  settings that stay until changed: usage page, logical maximum,
 *           report size (bits per field), report count, report ID
 *   local   settings for the next main item only: usages ("X", "Y", "button 1")
 *   main    "Input": that many fields of that size are in the report, here
 * An interface can send several kinds of report, each starting with its own
 * report ID byte, so we keep the bit position for each ID separately. We note
 * where X, Y and buttons 1-3 land, and use the first report that has X and Y.
 * Everything else is counted (for the bit positions) and skipped. */
#define ITEM_MAIN        0
#define ITEM_GLOBAL      1
#define ITEM_LOCAL       2
#define MAIN_INPUT       8
#define GLOBAL_PAGE      0
#define GLOBAL_MAXIMUM   2
#define GLOBAL_SIZE      7
#define GLOBAL_REPORT_ID 8
#define GLOBAL_COUNT     9
#define LOCAL_USAGE      0
#define LOCAL_USAGE_MIN  1
#define INPUT_CONSTANT   1    /* padding, not data */
#define INPUT_RELATIVE   4    /* how far it moved, not where it is */
#define LONG_ITEM        0xfe /* a rare item form, skipped whole */
#define PAGE_DESKTOP     1
#define PAGE_BUTTON      9
#define USAGE_X          0x30
#define USAGE_Y          0x31
#define MAX_USAGES       8
#define USAGE_MASK       0xffff /* a 4-byte usage holds its page in the top half */
#define REPORT_ID_BITS   8
#define MAX_REPORTS      4    /* report IDs we keep track of per interface */

/* One kind of report: its ID, how many bits we've counted, what's where. */
struct report {
    int id, bit;
    struct hid_layout layout;
};

/* The field at the report's current bit has this page and usage: one we want? */
static void note_field(struct report *r, uint32_t page, uint32_t usage, int size,
                       uint32_t maximum, int relative)
{
    struct hid_field field = {r->bit, size, maximum};
    struct hid_layout *layout = &r->layout;
    if (page == PAGE_DESKTOP && usage == USAGE_X && !layout->x.size) {
        layout->x = field;
        layout->relative = relative;
    } else if (page == PAGE_DESKTOP && usage == USAGE_Y && !layout->y.size) {
        layout->y = field;
    } else if (page == PAGE_BUTTON && usage >= 1 && usage <= 3 && !layout->buttons[usage - 1].size) {
        layout->buttons[usage - 1] = field;
    }
}

/* The report with this ID: found, or started (its fields begin after the ID byte). */
static struct report *find_report(struct report *reports, int *count, int id)
{
    for (int i = 0; i < *count; i++) {
        if (reports[i].id == id) {
            return &reports[i];
        }
    }
    if (*count == MAX_REPORTS) {
        return 0;
    }
    reports[*count] = (struct report){id, id ? REPORT_ID_BITS : 0, {0}};
    reports[*count].layout.report_id = id;
    return &reports[(*count)++];
}

int hid_parse_pointer(const uint8_t *d, int length, struct hid_layout *layout)
{
    uint32_t page = 0, maximum = 0, size = 0, count = 0, usage_min = 0;
    uint32_t usages[MAX_USAGES];
    int usage_count = 0, report_count = 0;
    struct report reports[MAX_REPORTS];
    struct report *current = find_report(reports, &report_count, 0);

    for (int i = 0; i < length && current;) {
        uint8_t prefix = d[i];
        if (prefix == LONG_ITEM) {
            i += 3 + (i + 1 < length ? d[i + 1] : 0);
            continue;
        }
        int data_bytes = (prefix & 3) == 3 ? 4 : prefix & 3;
        if (i + 1 + data_bytes > length) {
            break;
        }
        uint32_t value = 0;
        for (int k = 0; k < data_bytes; k++) {
            value |= (uint32_t)d[i + 1 + k] << (8 * k);
        }
        int type = (prefix >> 2) & 3, tag = prefix >> 4;
        i += 1 + data_bytes;

        if (type == ITEM_GLOBAL) {
            if (tag == GLOBAL_PAGE) {
                page = value;
            } else if (tag == GLOBAL_MAXIMUM) {
                maximum = value;
            } else if (tag == GLOBAL_SIZE) {
                size = value;
            } else if (tag == GLOBAL_COUNT) {
                count = value;
            } else if (tag == GLOBAL_REPORT_ID) {
                current = find_report(reports, &report_count, (int)value);
            }
        } else if (type == ITEM_LOCAL) {
            if (tag == LOCAL_USAGE && usage_count < MAX_USAGES) {
                usages[usage_count++] = value & USAGE_MASK;
            } else if (tag == LOCAL_USAGE_MIN) {
                usage_min = value;
            }
        } else if (type == ITEM_MAIN) {
            if (tag == MAIN_INPUT) {
                for (uint32_t k = 0; k < count; k++) {
                    /* Usages are listed one per field, the last one repeating,
                     * or given as a range starting at usage_min. */
                    uint32_t usage = usage_count ? usages[k < (uint32_t)usage_count ? k : (uint32_t)usage_count - 1]
                                                 : usage_min + k;
                    if (!(value & INPUT_CONSTANT)) {
                        note_field(current, page, usage, (int)size, maximum,
                                   (value & INPUT_RELATIVE) != 0);
                    }
                    current->bit += (int)size;
                }
            }
            usage_count = 0; /* local settings end with each main item */
            usage_min = 0;
        }
    }
    for (int i = 0; i < report_count; i++) {
        *layout = reports[i].layout;
        if (layout->x.size && layout->y.size) {
            layout->x.maximum = layout->x.maximum ? layout->x.maximum : 1;
            layout->y.maximum = layout->y.maximum ? layout->y.maximum : 1;
#ifdef USB_DEBUG
            kprintf("usbdbg: pointer: report ID %d, %s, X at bit %d (%d bits, max %u), Y at bit "
                    "%d (%d bits), buttons at bits %d %d %d\n",
                    layout->report_id, layout->relative ? "relative" : "absolute",
                    layout->x.offset, layout->x.size, layout->x.maximum, layout->y.offset,
                    layout->y.size, layout->buttons[0].offset, layout->buttons[1].offset,
                    layout->buttons[2].offset);
#endif
            return 0;
        }
    }
    return -1;
}
