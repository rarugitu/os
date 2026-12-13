/*
 * hid.h — keyboards, mice and tablets (PRD 0010 HID-1 to HID-7)
 *
 * USB keyboards and pointing devices are "HID" devices (Human Interface
 * Device). drivers/usb.c sets them up and passes their reports here;
 * drivers/hid.c turns them into characters for the console and a pointer
 * position for the screen and the `mouse` command.
 */
#ifndef DRIVERS_HID_H
#define DRIVERS_HID_H

#include <stdint.h>

#define HID_KEYBOARD 1 /* boot protocol: 8-byte reports of keys held down */
#define HID_MOUSE    2 /* boot protocol: buttons and relative movement */
#define HID_POINTER  3 /* X, Y and buttons found in its report descriptor (HID-7) */

/* Where a pointer's fields are in its reports, from its report descriptor. */
struct hid_field {
    int offset, size; /* in bits; size 0: not found */
    uint32_t maximum; /* the largest value, for absolute X and Y */
};
struct hid_layout {
    int report_id; /* the first byte of its reports, or 0 if they have none */
    int relative;  /* 1: X and Y say how far it moved; 0: where it is */
    struct hid_field x, y, buttons[3];
};

/* A device of this kind appeared, or went away. */
void hid_attach(int kind);
void hid_detach(int kind);

/* Read a pointer's report descriptor: 0 if X and Y were found (*layout says where). */
int hid_parse_pointer(const uint8_t *descriptor, int length, struct hid_layout *layout);

/* A report arrived from an interface of this kind (for HID_POINTER, with this layout). */
void hid_report(int kind, const struct hid_layout *layout, const uint8_t *report, int length);

/* The next character typed on a USB keyboard, or -1 if there is none. */
int hid_getc(void);
int hid_key_waiting(void);

/* The pointer: is there a mouse or tablet, where is it, which buttons are
 * down (bit 0 left, 1 right, 2 middle, as USB numbers them). */
struct hid_pointer {
    int present;
    int x, y;
    uint32_t buttons;
};
void hid_pointer(struct hid_pointer *state);

#endif /* DRIVERS_HID_H */
