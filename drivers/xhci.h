/*
 * xhci.h — the USB 3 controller (xHCI), as drivers/usb.c uses it (PRD 0010 USB-1)
 *
 * drivers/xhci.c knows the controller: its registers, its rings in memory,
 * its commands. drivers/usb.c knows USB devices: what to ask them, in which
 * order. This header is the line between the two.
 *
 * Ports and slots: a port is a socket on the controller (numbered from 1).
 * A slot is the controller's record of one attached device (also from 1),
 * handed out by xhci_enable_slot().
 *
 * Devices behind hubs (USB-4) aren't on a controller port themselves. The
 * controller finds them by their "route string": the hub port at each step
 * down from the controller's port, 4 bits each, the nearest hub first.
 *
 *   controller port 1 ── hub ── its port 3 ── hub ── its port 2 ── keyboard
 *   the keyboard's place: port 1, route 0x23 (Heniek writes it "port 1.3.2")
 */
#ifndef DRIVERS_XHCI_H
#define DRIVERS_XHCI_H

#include <stdint.h>

/* Port speeds, as the controller reports them (xHCI 1.2, table 7-13). */
#define SPEED_FULL  1 /* USB 1.1, 12 Mb/s: most keyboards and mice */
#define SPEED_LOW   2 /* USB 1.1, 1.5 Mb/s */
#define SPEED_HIGH  3 /* USB 2.0, 480 Mb/s */
#define SPEED_SUPER 4 /* USB 3, 5 Gb/s: Parallels' keyboard and mouse (USB-8) */

#define XHCI_MAX_SLOTS     8   /* devices at once */
#define XHCI_BUFFER_SIZE   512 /* per slot, for descriptors */
#define XHCI_REPORT_SIZE   64  /* per channel, for interrupt reports */
#define XHCI_CHANNELS      2   /* interrupt endpoints per device: one per HID interface */

/* Where a device is (xHCI 1.2, section 4.3.3 and the slot context, 6.2.2). A
 * low- or full-speed device behind a high-speed hub also names that hub's
 * slot and port: the hub's "transaction translator" (TT) speaks the slow
 * speeds on its behalf, and the controller must know which one it is. */
struct xhci_place {
    int port;         /* the controller's port it hangs off, directly or through hubs */
    uint32_t route;   /* hub ports on the way down, 4 bits each; 0: right on the port */
    int speed;        /* SPEED_... */
    int tt_slot, tt_port; /* its transaction translator; 0: none needed */
};

/* Take the controller from the firmware, reset it, and start it. Returns
 * the number of ports, or -1 (after printing why). */
int xhci_init(uint64_t registers);

/* A port's state: connected? its speed. And clearing its "something changed"
 * flags, so the controller reports the next change; returns 1 if one of them
 * was "a device was connected or disconnected". */
int xhci_port_connected(int port);
int xhci_port_speed(int port);
int xhci_port_clear_changes(int port);
/* Reset the port (if it isn't enabled yet) and wait until it is. 0 if it worked. */
int xhci_port_reset(int port);

/* Slots: get one (returns the slot ID, or -1), give it back. */
int xhci_enable_slot(void);
void xhci_disable_slot(int slot);

/* Give the device in `slot` (at `place`) its address, with endpoint 0
 * accepting packets of max_packet bytes. 0 if it worked. */
int xhci_address_device(int slot, const struct xhci_place *place, int max_packet);
/* The device in `slot` is a hub with `ports` ports (and, if high speed, a TT
 * that needs `think_time`, 0-3). The controller learns it together with the
 * hub's status endpoint (xhci_configure_interrupt_in), so call this first. */
void xhci_set_hub(int slot, int ports, int think_time);
/* Change endpoint 0's packet size, once the device has told us its real one. */
int xhci_set_max_packet(int slot, int max_packet);

/* A control transfer on endpoint 0: a USB request, with up to `length`
 * bytes of data in (request_type bit 7 set) or out, through the slot's
 * buffer (xhci_buffer). Returns 0 if the device accepted it. */
int xhci_control(int slot, uint8_t request_type, uint8_t request, uint16_t value,
                 uint16_t index, uint16_t length);
uint8_t *xhci_buffer(int slot);
uint8_t *xhci_report(int slot, int channel);

/* Set up an interrupt-IN endpoint (number 1-15) as the slot's channel 0 or 1,
 * then ask it for one report at a time: the answer arrives through
 * usb_report_received(). A device can have one per HID interface: Parallels'
 * pointer has an absolute one and a relative one. A hub has one: "these of
 * my ports changed". */
int xhci_configure_interrupt_in(int slot, int channel, int endpoint, int max_packet,
                                int interval, int max_burst);
void xhci_request_report(int slot, int channel, int length);
/* Get an interrupt endpoint going again after a failed report. 0 if it worked. */
int xhci_restart_interrupt(int slot, int channel);

/* Handle everything the controller has reported since the last call. */
void xhci_poll(void);

/* Called by xhci_poll (defined in drivers/usb.c): a port changed, or an
 * interrupt endpoint delivered `length` bytes (or failed: then `length` is
 * minus the controller's completion code, xHCI 1.2 table 6-90). */
void usb_port_changed(int port);
void usb_report_received(int slot, int channel, int length);

#endif /* DRIVERS_XHCI_H */
