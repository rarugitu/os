/*
 * usb.c — how a USB device introduces itself (PRD 0010 USB-2, USB-3, USB-5, USB-6, USB-8)
 *
 * When something is plugged into a port, the controller notices and tells
 * us (a port event, drivers/xhci.c). Then we "enumerate" the device:
 *
 *   1. reset the port; read the device's speed
 *   2. Enable Slot: the controller makes a record for the device
 *   3. Address Device: the device gets its USB address
 *   4. GET_DESCRIPTOR(device): "who are you?" (vendor, product, class,
 *      and how big its control packets are)
 *   5. GET_DESCRIPTOR(configuration): "what can you do?" A list of
 *      interfaces (each with a class: 3 = HID, keyboards and mice) and their
 *      endpoints (the channels data flows through)
 *   6. SET_CONFIGURATION: "do that, please"
 *   7. for a keyboard or mouse: switch it to the simple "boot protocol"
 *      reports, set up its interrupt-IN endpoint, and ask for the first report
 *
 * Descriptors come from the device, so they're checked as they're read: a
 * broken device can't make the kernel read past its buffer (USB-3).
 *
 * Unplugging is noticed the same way: a port event, no device any more, and
 * we give its slot back (USB-5). The controller queues events in memory, so
 * polling (no interrupts) never loses one, it only notices it a bit later.
 *
 * Hubs (USB-4) are devices too, with ports of their own. We switch their
 * ports on, and they tell us which port changed through their own
 * interrupt endpoint (a bitmap: bit 3 = "something happened on port 3").
 * For each, we ask the hub for that port's status, reset the port through
 * the hub, and enumerate what's there just like above. A device behind
 * hubs is named by the way down: "port 1.3.2" is port 2 of the hub on port
 * 3 of the hub on the controller's port 1. On the Pi, every USB-A socket is
 * behind such a hub.
 *
 * Read next: drivers/hid.c, which turns reports into keys and pointer moves.
 * Reference: USB 2.0 specification, chapter 9 (requests and descriptors) and
 *            chapter 11 (hubs); USB 3.2, section 9.6.7 (SuperSpeed endpoint
 *            companion).
 */
#include <stdint.h>

#include "drivers/usb.h"
#include "drivers/hid.h"
#include "drivers/pci.h"
#include "drivers/xhci.h"
#include "cpu/cpu.h"
#include "cpu/mmu.h"
#include "kernel/kernel.h"
#include "lib/string.h"

#define MAX_PORTS 31 /* port numbers fit in one 32-bit "pending" mask */
#define MAX_FAILURES 3 /* reports failing in a row before we give up on a device */
#define XHCI_REGISTERS_SIZE (64 * 1024) /* enough of BAR0 to cover every register */

/* USB requests (USB 2.0, tables 9-2 to 9-5; HID 1.11, section 7.2). */
#define TO_HOST            0x80 /* request type: device to host, standard, to the device */
#define TO_HOST_INTERFACE  0x81 /* ...addressed to an interface */
#define TO_DEVICE          0x00
#define CLASS_TO_INTERFACE 0x21 /* host to device, class request, to an interface */
#define GET_DESCRIPTOR     6
#define SET_CONFIGURATION  9
#define SET_IDLE           0x0a /* HID: only report changes */
#define SET_PROTOCOL       0x0b /* HID: 0 = boot protocol */
#define DESCRIPTOR_DEVICE  1
#define DESCRIPTOR_CONFIG  2
#define DESCRIPTOR_INTERFACE 4
#define DESCRIPTOR_ENDPOINT  5
#define DESCRIPTOR_HID       0x21
#define DESCRIPTOR_REPORT    0x22
#define DESCRIPTOR_COMPANION 0x30 /* SuperSpeed endpoint companion */
#define DEVICE_DESCRIPTOR_SIZE 18
#define CONFIG_HEADER_SIZE     9
#define FIRST_PACKET           8  /* read this much first: enough to learn the packet size */
#define CLASS_HID      3
#define SUBCLASS_BOOT  1
#define PROTOCOL_KEYBOARD 1
#define PROTOCOL_MOUSE    2
#define ENDPOINT_IN        0x80
#define ENDPOINT_NUMBER    0x0f
#define ENDPOINT_INTERRUPT 3
#define ENDPOINT_TYPE_MASK 3
#define PACKET_SIZE_MASK   0x7ff

/* Hubs (USB 2.0, chapter 11.24): class requests to the hub or one of its ports. */
#define CLASS_HUB          9
#define HUB_TO_HOST        0xa0 /* class request, device to host, to the hub */
#define PORT_TO_HOST       0xa3 /* ...to one of its ports */
#define TO_PORT            0x23 /* class request, host to device, to a port */
#define GET_STATUS         0
#define CLEAR_FEATURE      1
#define SET_FEATURE        3
#define DESCRIPTOR_HUB     0x29
#define HUB_DESCRIPTOR_SIZE 7   /* up to the power-on time: all we read */
#define FEATURE_RESET      4    /* port features (table 11-17) */
#define FEATURE_POWER      8
#define FEATURE_C_CONNECTION 16 /* "C_": clear the "it changed" bit */
#define FEATURE_C_RESET    20
#define STATUS_CONNECTED   (1u << 0) /* wPortStatus (table 11-21) */
#define STATUS_ENABLED     (1u << 1)
#define STATUS_LOW_SPEED   (1u << 9)
#define STATUS_HIGH_SPEED  (1u << 10)
#define CHANGE_CONNECTION  (1u << 0) /* wPortChange (table 11-22) */
#define CHANGE_RESET       (1u << 4)
#define MAX_HUB_PORTS      15   /* a hub port is 4 bits in a route string */
#define HUBS_DEEP          3    /* hubs in a chain: the Pi's own, plus two (D4) */
#define KIND_HUB           0x10 /* a channel that is a hub's "ports changed" endpoint */
#define RESET_TRIES        50   /* 10 ms apart: a port reset takes 10-20 ms */
#define RECOVERY_MS        10   /* after a reset, before talking to the device (TRSTRCY) */

/* What we learned from a configuration descriptor: its HID interfaces with
 * an interrupt-IN endpoint (up to XHCI_CHANNELS), and the first one's class. */
struct interface {
    int number, class, subclass, protocol;
    int endpoint, max_packet, interval, burst; /* endpoint 0: none found */
    int report_length;                         /* HID: its report descriptor's size */
};

/* A device in use. Each HID interface we use is one "channel": Parallels'
 * pointer, for example, has an absolute one and a relative one. A hub's
 * only channel is its "ports changed" endpoint. */
static struct {
    const char *name; /* "keyboard", "mouse", "tablet", "hub"; 0: slot not in use */
    struct xhci_place place;
    int depth;    /* how many hubs it's behind */
    int failures; /* reports failed in a row */
    int hub_ports;        /* a hub: how many ports it has; 0: not a hub */
    uint32_t hub_in_use;  /* its ports with something on them dealt with, one bit each */
    uint32_t hub_changes; /* its ports with news */
    struct {
        int kind; /* HID_KEYBOARD, HID_MOUSE, HID_POINTER; 0: channel not used */
        int report_size;
        struct hid_layout layout; /* HID_POINTER: where its fields are */
    } channels[XHCI_CHANNELS];
} devices[XHCI_MAX_SLOTS + 1];
static uint32_t restart_channels; /* channels whose last report failed: bit slot*2+channel */

static struct pci_device controller;
static int controller_found;
static const char *controller_problem;
static int port_count;
static uint8_t port_in_use[MAX_PORTS + 1]; /* something on it was dealt with */
static uint32_t pending_ports;             /* ports with news, one bit each */
static uint32_t pending_hubs;              /* hubs (by slot) with ports with news */

static uint32_t little16(const uint8_t *bytes)
{
    return bytes[0] | (uint32_t)bytes[1] << 8;
}

static int get_descriptor(int slot, int type, uint16_t length)
{
    return xhci_control(slot, TO_HOST, GET_DESCRIPTOR, (uint16_t)(type << 8), 0, length);
}

/* Walk the configuration descriptor: a list of [length, type, ...] records.
 * Fills found[] with its HID interfaces that have an interrupt-IN endpoint,
 * and returns how many, or -1 if a record doesn't fit (a broken device). */
static int parse_configuration(const uint8_t *d, int total, struct interface *found,
                               int *first_class)
{
    struct interface current = {0};
    int count = 0, companion_next = 0;
    *first_class = -1;
    for (int i = 0; i < total;) {
        int length = d[i];
        if (length < 2 || i + length > total) {
            return -1; /* a record that doesn't fit: the device is broken */
        }
        int type = d[i + 1];
        if (type == DESCRIPTOR_INTERFACE && length >= 9) {
            current = (struct interface){d[i + 2], d[i + 5], d[i + 6], d[i + 7], 0, 0, 0, 0, 0};
            *first_class = *first_class < 0 ? current.class : *first_class;
        } else if (type == DESCRIPTOR_HID && length >= 9) {
            current.report_length = (int)little16(&d[i + 7]);
        } else if (type == DESCRIPTOR_ENDPOINT && length >= 7 && count < XHCI_CHANNELS &&
                   (current.class == CLASS_HID || current.class == CLASS_HUB) &&
                   !current.endpoint && (d[i + 2] & ENDPOINT_IN) &&
                   (d[i + 3] & ENDPOINT_TYPE_MASK) == ENDPOINT_INTERRUPT) {
            current.endpoint = d[i + 2] & ENDPOINT_NUMBER;
            current.max_packet = (int)(little16(&d[i + 4]) & PACKET_SIZE_MASK);
            current.interval = d[i + 6];
            found[count++] = current;
            companion_next = 1;
            i += length;
            continue;
        } else if (type == DESCRIPTOR_COMPANION && length >= 3 && companion_next) {
            found[count - 1].burst = d[i + 2]; /* USB-8: packets per interval, minus 1 */
        }
        companion_next = 0;
        i += length;
    }
    return count;
}

#ifdef USB_DEBUG
/* USB_DEBUG=1 builds (see the Makefile) print what devices tell us, for
 * finding out how a new machine's devices behave. Off in normal builds. */
static void dump(const char *what, int port, const uint8_t *bytes, int length)
{
    kprintf("usbdbg: port %d %s (%d bytes):", port, what, length);
    for (int i = 0; i < length; i++) {
        kprintf("%s%02x", i % 32 ? " " : "\n  ", bytes[i]);
    }
    kprintf("\n");
}

/* Every HID interface's report descriptor: the layout of its reports. */
static void dump_report_descriptors(int slot, int port, const uint8_t *config, int total)
{
    int interface = -1;
    for (int i = 0; i + 1 < total && config[i] >= 2; i += config[i]) {
        if (config[i + 1] == DESCRIPTOR_INTERFACE) {
            interface = config[i + 2];
        } else if (config[i + 1] == DESCRIPTOR_HID && i + 8 < total) {
            uint16_t length = (uint16_t)little16(&config[i + 7]);
            length = length > XHCI_BUFFER_SIZE ? XHCI_BUFFER_SIZE : length;
            if (xhci_control(slot, TO_HOST_INTERFACE, GET_DESCRIPTOR, DESCRIPTOR_REPORT << 8,
                             (uint16_t)interface, length) == 0) {
                kprintf("usbdbg: port %d interface %d is HID\n", port, interface);
                dump("report descriptor", port, xhci_buffer(slot), length);
            }
        }
    }
}
#endif

/* Wait a little: for a hub port to reset, or its power to come on. */
static void pause_ms(int ms)
{
    uint64_t end = read_sysreg(cntpct_el0) + read_sysreg(cntfrq_el0) * (uint64_t)ms / 1000;
    while (read_sysreg(cntpct_el0) < end) {
    }
}

/* A place as people read it: "5", or "1.3.2" behind hubs (the controller's
 * port, then the hub port at each step down, the way Linux writes it). */
static const char *place_name(const struct xhci_place *place)
{
    static char name[24];
    char *out = name;
    int port = place->port;
    for (uint32_t route = place->route << 4;; route >>= 4) {
        if (port >= 10) {
            *out++ = (char)('0' + port / 10);
        }
        *out++ = (char)('0' + port % 10);
        if (!(route >> 4)) {
            break;
        }
        port = (int)((route >> 4) & 0xf);
        *out++ = '.';
    }
    *out = 0;
    return name;
}

/* Print why a device couldn't be set up, and return -1. */
static int failed(const struct xhci_place *place, const char *what)
{
    kprintf("usb: device on port %s: %s\n", place_name(place), what);
    return -1;
}

/* A hub: read how many ports it has (and, if high speed, how long its TT
 * needs between transactions), and tell the controller. */
static int read_hub_descriptor(int slot)
{
    uint8_t *d = xhci_buffer(slot);
    if (xhci_control(slot, HUB_TO_HOST, GET_DESCRIPTOR, DESCRIPTOR_HUB << 8, 0,
                     HUB_DESCRIPTOR_SIZE) != 0 ||
        d[0] < HUB_DESCRIPTOR_SIZE || d[2] == 0) {
        return -1;
    }
    devices[slot].hub_ports = d[2] > MAX_HUB_PORTS ? MAX_HUB_PORTS : d[2];
    int think_time = devices[slot].place.speed == SPEED_HIGH ? (d[3] >> 5) & 3 : 0;
    xhci_set_hub(slot, devices[slot].hub_ports, think_time);
    return d[5] * 2; /* "power on to power good", in 2 ms units */
}

/* Steps 3 to 7 above, for the device in `slot`. Returns 0 if it's now in use. */
static int set_up_device(int slot, const struct xhci_place *place, int depth)
{
    uint8_t *buffer = xhci_buffer(slot);
    int speed = place->speed;
    int max_packet = speed == SPEED_SUPER ? 512 : speed == SPEED_HIGH ? 64 : 8;

    devices[slot].place = *place;
    devices[slot].depth = depth;
    devices[slot].hub_ports = 0;
    if (xhci_address_device(slot, place, max_packet) != 0) {
        return failed(place, "it didn't take an address");
    }
    /* The first 8 bytes tell endpoint 0's real packet size (for SuperSpeed,
     * as a power of two). Full-speed devices may use 8, 16, 32 or 64. */
    if (get_descriptor(slot, DESCRIPTOR_DEVICE, FIRST_PACKET) != 0) {
        return failed(place, "no device descriptor");
    }
    int real_packet = speed == SPEED_SUPER ? 1 << (buffer[7] & 0xf) : buffer[7];
    if (real_packet != max_packet && xhci_set_max_packet(slot, real_packet) != 0) {
        return failed(place, "can't use its packet size");
    }
    if (get_descriptor(slot, DESCRIPTOR_DEVICE, DEVICE_DESCRIPTOR_SIZE) != 0) {
        return failed(place, "no device descriptor");
    }
    uint32_t vendor = little16(&buffer[8]), product = little16(&buffer[10]);
    int device_class = buffer[4];

    if (get_descriptor(slot, DESCRIPTOR_CONFIG, CONFIG_HEADER_SIZE) != 0) {
        return failed(place, "no configuration descriptor");
    }
    int total = (int)little16(&buffer[2]);
    total = total > XHCI_BUFFER_SIZE ? XHCI_BUFFER_SIZE : total; /* bounded (USB-3) */
    if (total < CONFIG_HEADER_SIZE || get_descriptor(slot, DESCRIPTOR_CONFIG, (uint16_t)total)) {
        return failed(place, "no configuration descriptor");
    }
#ifdef KERNEL_TEST_BADDESC
    buffer[CONFIG_HEADER_SIZE] = 0xee; /* test build (TST-22): a record longer than the rest */
#endif
    struct interface found[XHCI_CHANNELS];
    int first_class, count = parse_configuration(buffer, total, found, &first_class);
    if (count < 0) {
        return failed(place, "broken configuration descriptor");
    }
    int configuration = buffer[5];
#ifdef USB_DEBUG
    static uint8_t config[XHCI_BUFFER_SIZE];
    memcpy(config, buffer, (unsigned long)total);
    kprintf("usbdbg: port %s speed %d device %04x:%04x class %d, endpoint 0 packet %d\n",
            place_name(place), speed, vendor, product, device_class, real_packet);
    dump("configuration", place->port, config, total);
    dump_report_descriptors(slot, place->port, config, total);
#endif

    /* What each interface is: a hub (USB 2 only: a USB 3 hub also shows up
     * as a USB 2 hub, on the USB 2 side of the same socket), a boot keyboard
     * or mouse, or a pointer described by its report descriptor (HID-7).
     * Others are skipped. */
    int used = 0;
    devices[slot].name = 0;
    for (int c = 0; c < count; c++) {
        struct interface *f = &found[c];
        int kind = 0;
        if (f->class == CLASS_HUB) {
            kind = speed == SPEED_SUPER ? 0 : KIND_HUB;
        } else if (f->subclass == SUBCLASS_BOOT && f->protocol == PROTOCOL_KEYBOARD) {
            kind = HID_KEYBOARD;
        } else if (f->subclass == SUBCLASS_BOOT && f->protocol == PROTOCOL_MOUSE) {
            kind = HID_MOUSE;
        } else if (f->report_length > 0) {
            uint16_t length = (uint16_t)(f->report_length > XHCI_BUFFER_SIZE ? XHCI_BUFFER_SIZE
                                                                              : f->report_length);
            if (xhci_control(slot, TO_HOST_INTERFACE, GET_DESCRIPTOR, DESCRIPTOR_REPORT << 8,
                             (uint16_t)f->number, length) == 0 &&
                hid_parse_pointer(buffer, length, &devices[slot].channels[c].layout) == 0) {
                kind = HID_POINTER;
            }
        }
        devices[slot].channels[c].kind = kind;
        used += kind != 0;
#ifdef USB_DEBUG
        kprintf("usbdbg: port %s channel %d: interface %d, kind %d, endpoint %d, packet %d, "
                "interval %d, burst %d\n",
                place_name(place), c, f->number, kind, f->endpoint, f->max_packet, f->interval,
                f->burst);
#endif
    }
    /* Its name says everything it has: many mice have a keyboard interface
     * too (for extra buttons), so they're a "keyboard and mouse". A pointer
     * is a "mouse" if it moves by steps, a "tablet" if it says where it is. */
    int keyboard = 0;
    const char *pointer = 0;
    for (int c = 0; c < count; c++) {
        int kind = devices[slot].channels[c].kind;
        int relative = kind == HID_MOUSE || devices[slot].channels[c].layout.relative;
        if (kind == KIND_HUB) {
            devices[slot].name = "hub";
        } else if (kind == HID_KEYBOARD) {
            keyboard = 1;
        } else if (kind && !pointer) {
            pointer = relative ? "mouse" : "tablet";
        }
    }
    if (keyboard) {
        devices[slot].name = !pointer ? "keyboard"
                             : strcmp(pointer, "mouse") == 0 ? "keyboard and mouse"
                                                             : "keyboard and tablet";
    } else if (pointer) {
        devices[slot].name = pointer;
    }
    if (!used) {
        kprintf("usb: unsupported device 0x%04x:0x%04x (class %d) on port %s\n", vendor, product,
                device_class ? device_class : first_class, place_name(place));
        devices[slot].name = 0;
        return -1;
    }
    if (found[0].class == CLASS_HUB && depth >= HUBS_DEEP) {
        kprintf("usb: hub too deep on port %s, skipped\n", place_name(place)); /* D4 */
        devices[slot].name = 0;
        return -1;
    }

    if (xhci_control(slot, TO_DEVICE, SET_CONFIGURATION, (uint16_t)configuration, 0, 0) != 0) {
        devices[slot].name = 0;
        return failed(place, "it refused its configuration");
    }
    int power_ms = 0;
    for (int c = 0; c < count; c++) {
        int kind = devices[slot].channels[c].kind;
        uint16_t interface = (uint16_t)found[c].number;
        if (kind == KIND_HUB) {
            power_ms = read_hub_descriptor(slot); /* before its endpoint: see xhci_set_hub */
            if (power_ms < 0) {
                devices[slot].name = 0;
                return failed(place, "no hub descriptor");
            }
        } else if (kind) {
            if (kind != HID_POINTER) {
                xhci_control(slot, CLASS_TO_INTERFACE, SET_PROTOCOL, 0, interface, 0); /* boot */
            }
            xhci_control(slot, CLASS_TO_INTERFACE, SET_IDLE, 0, interface, 0); /* may stall */
        } else {
            continue;
        }
        if (xhci_configure_interrupt_in(slot, c, found[c].endpoint, found[c].max_packet,
                                        found[c].interval, found[c].burst) != 0) {
            devices[slot].name = 0;
            return failed(place, "can't set up its endpoint");
        }
    }

    devices[slot].failures = 0;
    for (int c = 0; c < count; c++) {
        int kind = devices[slot].channels[c].kind;
        int size = found[c].max_packet < XHCI_REPORT_SIZE ? found[c].max_packet : XHCI_REPORT_SIZE;
        devices[slot].channels[c].report_size = size;
        if (kind) {
            if (kind != KIND_HUB) {
                hid_attach(kind);
            }
            xhci_request_report(slot, c, size);
        }
    }
    if (!devices[slot].hub_ports) {
        kprintf("usb: %s on port %s\n", devices[slot].name, place_name(place));
        return 0;
    }
    /* A hub: switch its ports on, then look at every one of them (in
     * handle_hubs()), as if each had just told us something changed. */
    kprintf("usb: hub with %d ports on port %s\n", devices[slot].hub_ports, place_name(place));
    for (int port = 1; port <= devices[slot].hub_ports; port++) {
        xhci_control(slot, TO_PORT, SET_FEATURE, FEATURE_POWER, (uint16_t)port, 0);
    }
    pause_ms(power_ms);
    devices[slot].hub_in_use = 0;
    devices[slot].hub_changes = ((1u << devices[slot].hub_ports) - 1) << 1; /* bits 1..ports */
    pending_hubs |= 1u << slot;
    return 0;
}

/* Enumerate the device at `place`, whose port has just been reset. */
static void attach(const struct xhci_place *place, int depth)
{
    int slot = xhci_enable_slot();
    if (slot < 0) {
        failed(place, "no free slot");
        return;
    }
    if (set_up_device(slot, place, depth) != 0) {
        xhci_disable_slot(slot);
    }
}

/* A device on one of the controller's own ports. */
static void attach_to_controller(int port)
{
    struct xhci_place place = {port, 0, 0, 0, 0};
    port_in_use[port] = 1;
    xhci_port_clear_changes(port); /* we've seen this connection: don't report it again */
    if (xhci_port_reset(port) != 0) {
        failed(&place, "the port didn't reset");
        return;
    }
    place.speed = xhci_port_speed(port);
    attach(&place, 0);
}

/* The device at `place` is gone, and with it, if it was a hub, everything
 * behind it: every device whose way down starts with the same steps. */
static void detach(const struct xhci_place *place, int depth)
{
    uint32_t steps = (1u << (4 * depth)) - 1; /* the route's first `depth` hub ports */
    for (int slot = 1; slot <= XHCI_MAX_SLOTS; slot++) {
        struct xhci_place *p = &devices[slot].place;
        if (!devices[slot].name || p->port != place->port || devices[slot].depth < depth ||
            (p->route & steps) != place->route) {
            continue;
        }
        kprintf("usb: %s removed from port %s\n", devices[slot].name, place_name(p));
        for (int c = 0; c < XHCI_CHANNELS; c++) {
            int kind = devices[slot].channels[c].kind;
            if (kind && kind != KIND_HUB) {
                hid_detach(kind);
            }
            devices[slot].channels[c].kind = 0;
        }
        devices[slot].name = 0;
        devices[slot].hub_ports = 0;
        xhci_disable_slot(slot);
    }
}

/* Reset port `port` of the hub in `hub`, through the hub, and learn the
 * speed of the device on it. 0 if it worked. */
static int reset_hub_port(int hub, int port, struct xhci_place *child)
{
    uint8_t *status = xhci_buffer(hub);
    xhci_control(hub, TO_PORT, SET_FEATURE, FEATURE_RESET, (uint16_t)port, 0);
    for (int tries = 0;; tries++) {
        pause_ms(RECOVERY_MS);
        if (xhci_control(hub, PORT_TO_HOST, GET_STATUS, 0, (uint16_t)port, 4) != 0 ||
            tries == RESET_TRIES) {
            return -1;
        }
        if (little16(&status[2]) & CHANGE_RESET) {
            break;
        }
    }
    uint32_t state = little16(status);
    xhci_control(hub, TO_PORT, CLEAR_FEATURE, FEATURE_C_RESET, (uint16_t)port, 0);
    if (!(state & STATUS_ENABLED)) {
        return -1;
    }
    child->speed = (state & STATUS_LOW_SPEED)    ? SPEED_LOW
                   : (state & STATUS_HIGH_SPEED) ? SPEED_HIGH
                                                 : SPEED_FULL;
    /* A slow device right behind a high-speed hub: that hub translates for
     * it. Behind a full-speed hub it keeps the one that hub has, if any. */
    if (child->speed == SPEED_HIGH) {
        child->tt_slot = child->tt_port = 0;
    } else if (devices[hub].place.speed == SPEED_HIGH) {
        child->tt_slot = hub;
        child->tt_port = port;
    }
    pause_ms(RECOVERY_MS); /* the device gets 10 ms to recover (USB 2.0, 7.1.7.5) */
    return 0;
}

/* Something changed on port `port` of the hub in `hub`: a device arrived or left. */
static void hub_port_changed(int hub, int port)
{
    uint8_t *status = xhci_buffer(hub);
    if (xhci_control(hub, PORT_TO_HOST, GET_STATUS, 0, (uint16_t)port, 4) != 0) {
        return;
    }
    uint32_t state = little16(status), change = little16(&status[2]);
    if (change & CHANGE_CONNECTION) {
        xhci_control(hub, TO_PORT, CLEAR_FEATURE, FEATURE_C_CONNECTION, (uint16_t)port, 0);
    }
    struct xhci_place child = devices[hub].place; /* the hub's way down, one step further */
    child.route |= (uint32_t)port << (4 * devices[hub].depth);
    int depth = devices[hub].depth + 1;
    uint32_t bit = 1u << port;
    if ((devices[hub].hub_in_use & bit) &&
        (!(state & STATUS_CONNECTED) || (change & CHANGE_CONNECTION))) {
        devices[hub].hub_in_use &= ~bit;
        console_start_line();
        detach(&child, depth);
    }
    if ((state & STATUS_CONNECTED) && !(devices[hub].hub_in_use & bit)) {
        devices[hub].hub_in_use |= bit;
        console_start_line();
        if (reset_hub_port(hub, port, &child) != 0) {
            failed(&child, "the port didn't reset");
        } else {
            attach(&child, depth);
        }
    }
}

/* Every hub port with news. A hub set up here (a hub behind a hub) adds its
 * own ports to the list, so they're seen to in the same loop. */
static void handle_hubs(void)
{
    while (pending_hubs) {
        int hub = __builtin_ctz(pending_hubs);
        pending_hubs &= ~(1u << hub);
        uint32_t changes = devices[hub].hub_changes;
        devices[hub].hub_changes = 0;
        for (int port = 1; port <= devices[hub].hub_ports; port++) {
            if (changes & (1u << port)) {
                hub_port_changed(hub, port);
            }
        }
    }
}

void usb_find_controller(void)
{
    if (pci_find(PCI_CLASS_XHCI, &controller, &controller_problem) == 0) {
        controller_found = 1;
        mmu_add_region(controller.bar0, XHCI_REGISTERS_SIZE, MMU_DEVICE);
    }
}

void usb_init(void)
{
    if (!controller_found) {
        if (controller_problem) {
            kprintf("usb: no USB controller (%s)\n", controller_problem);
        }
        return;
    }
    port_count = xhci_init(controller.bar0);
    if (port_count < 0) {
        return;
    }
    kprintf("usb: controller %04x:%04x at %02x:%02x.%u, %d ports\n", controller.vendor_id,
            controller.device_id, controller.bus, controller.device, controller.function,
            port_count);
    port_count = port_count > MAX_PORTS ? MAX_PORTS : port_count;
    int found = 0;
    for (int port = 1; port <= port_count; port++) {
        if (xhci_port_connected(port)) {
            attach_to_controller(port);
            found = 1;
        }
    }
    handle_hubs(); /* the devices behind hubs found above */
    if (!found) {
        kprintf("usb: no devices\n");
    }
}

void usb_port_changed(int port)
{
    if (port >= 1 && port <= port_count) {
        pending_ports |= 1u << port;
    }
}

void usb_report_received(int slot, int channel, int length)
{
    int kind = devices[slot].channels[channel].kind;
    if (!devices[slot].name || !kind) {
        return; /* not ours any more */
    }
    if (length < 0) {
        /* The device or the controller had a problem (or it's being
         * unplugged). Say so, and restart it from usb_poll: not from here,
         * we're in the middle of reading the controller's events. */
        console_start_line();
        kprintf("usb: %s on port %s: a report failed (code %d)\n", devices[slot].name,
                place_name(&devices[slot].place), -length);
        restart_channels |= 1u << (slot * XHCI_CHANNELS + channel);
        return;
    }
    devices[slot].failures = 0;
#ifdef USB_DEBUG
    dump(channel ? "report on channel 1" : "report on channel 0", devices[slot].place.port,
         xhci_report(slot, channel), length);
#endif
    if (kind == KIND_HUB) {
        /* A bitmap of the hub's ports with news (bit 0 is the hub itself).
         * They're looked at in usb_poll: not here, in the middle of reading
         * the controller's events. */
        const uint8_t *bits = xhci_report(slot, channel);
        devices[slot].hub_changes |= (bits[0] | (length > 1 ? (uint32_t)bits[1] << 8 : 0)) & ~1u;
        pending_hubs |= 1u << slot;
        xhci_request_report(slot, channel, devices[slot].channels[channel].report_size);
        return;
    }
    hid_report(kind, &devices[slot].channels[channel].layout, xhci_report(slot, channel), length);
    xhci_request_report(slot, channel, devices[slot].channels[channel].report_size);
}

/* Get a channel whose report failed going again, unless it keeps failing. */
static void restart(int slot, int channel)
{
    if (!devices[slot].name || !devices[slot].channels[channel].kind) {
        return; /* unplugged meanwhile */
    }
    if (++devices[slot].failures > MAX_FAILURES || xhci_restart_interrupt(slot, channel) != 0) {
        kprintf("usb: %s on port %s: giving up on it\n", devices[slot].name,
                place_name(&devices[slot].place));
        return;
    }
    xhci_request_report(slot, channel, devices[slot].channels[channel].report_size);
}

void usb_poll(void)
{
    xhci_poll();
    while (pending_ports) {
        int port = __builtin_ctz(pending_ports); /* the lowest port with news */
        pending_ports &= ~(1u << port);
        int reconnected = xhci_port_clear_changes(port);
        int connected = xhci_port_connected(port);
#ifdef USB_DEBUG
        kprintf("usbdbg: port %d changed: connected %d, reconnected %d\n", port, connected,
                reconnected);
#endif
        if (port_in_use[port] && (!connected || reconnected)) {
            struct xhci_place place = {port, 0, 0, 0, 0};
            port_in_use[port] = 0;
            console_start_line(); /* the shell may be waiting after its "> " */
            detach(&place, 0);
        }
        if (connected && !port_in_use[port]) {
            console_start_line();
            attach_to_controller(port);
        }
    }
    handle_hubs();
    while (restart_channels) {
        int bit = __builtin_ctz(restart_channels);
        restart_channels &= ~(1u << bit);
        restart(bit / XHCI_CHANNELS, bit % XHCI_CHANNELS);
    }
}
