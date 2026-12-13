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
 * Read next: drivers/hid.c, which turns reports into keys and pointer moves.
 * Reference: USB 2.0 specification, chapter 9 (requests and descriptors);
 *            USB 3.2, section 9.6.7 (SuperSpeed endpoint companion).
 */
#include <stdint.h>

#include "drivers/usb.h"
#include "drivers/hid.h"
#include "drivers/pci.h"
#include "drivers/xhci.h"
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

/* What we learned from a configuration descriptor: its HID interfaces with
 * an interrupt-IN endpoint (up to XHCI_CHANNELS), and the first one's class. */
struct interface {
    int number, class, subclass, protocol;
    int endpoint, max_packet, interval, burst; /* endpoint 0: none found */
    int report_length;                         /* HID: its report descriptor's size */
};

/* A device in use. Each HID interface we use is one "channel": Parallels'
 * pointer, for example, has an absolute one and a relative one. */
static struct {
    const char *name; /* "keyboard", "mouse", "tablet"; 0: slot not in use */
    int port;
    int failures; /* reports failed in a row */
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
                   current.class == CLASS_HID && !current.endpoint && (d[i + 2] & ENDPOINT_IN) &&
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

/* Print why a device couldn't be set up, and return -1. */
static int failed(int port, const char *what)
{
    kprintf("usb: device on port %d: %s\n", port, what);
    return -1;
}

/* Steps 3 to 7 above, for the device in `slot`. Returns 0 if it's now in use. */
static int set_up_device(int slot, int port, int speed)
{
    uint8_t *buffer = xhci_buffer(slot);
    int max_packet = speed == SPEED_SUPER ? 512 : speed == SPEED_HIGH ? 64 : 8;

    if (xhci_address_device(slot, port, speed, max_packet) != 0) {
        return failed(port, "it didn't take an address");
    }
    /* The first 8 bytes tell endpoint 0's real packet size (for SuperSpeed,
     * as a power of two). Full-speed devices may use 8, 16, 32 or 64. */
    if (get_descriptor(slot, DESCRIPTOR_DEVICE, FIRST_PACKET) != 0) {
        return failed(port, "no device descriptor");
    }
    int real_packet = speed == SPEED_SUPER ? 1 << (buffer[7] & 0xf) : buffer[7];
    if (real_packet != max_packet && xhci_set_max_packet(slot, real_packet) != 0) {
        return failed(port, "can't use its packet size");
    }
    if (get_descriptor(slot, DESCRIPTOR_DEVICE, DEVICE_DESCRIPTOR_SIZE) != 0) {
        return failed(port, "no device descriptor");
    }
    uint32_t vendor = little16(&buffer[8]), product = little16(&buffer[10]);
    int device_class = buffer[4];

    if (get_descriptor(slot, DESCRIPTOR_CONFIG, CONFIG_HEADER_SIZE) != 0) {
        return failed(port, "no configuration descriptor");
    }
    int total = (int)little16(&buffer[2]);
    total = total > XHCI_BUFFER_SIZE ? XHCI_BUFFER_SIZE : total; /* bounded (USB-3) */
    if (total < CONFIG_HEADER_SIZE || get_descriptor(slot, DESCRIPTOR_CONFIG, (uint16_t)total)) {
        return failed(port, "no configuration descriptor");
    }
#ifdef KERNEL_TEST_BADDESC
    buffer[CONFIG_HEADER_SIZE] = 0xee; /* test build (TST-22): a record longer than the rest */
#endif
    struct interface found[XHCI_CHANNELS];
    int first_class, count = parse_configuration(buffer, total, found, &first_class);
    if (count < 0) {
        return failed(port, "broken configuration descriptor");
    }
    int configuration = buffer[5];
#ifdef USB_DEBUG
    static uint8_t config[XHCI_BUFFER_SIZE];
    memcpy(config, buffer, (unsigned long)total);
    kprintf("usbdbg: port %d speed %d device %04x:%04x class %d, endpoint 0 packet %d\n", port,
            speed, vendor, product, device_class, real_packet);
    dump("configuration", port, config, total);
    dump_report_descriptors(slot, port, config, total);
#endif

    /* What each HID interface is: a boot keyboard or mouse, or a pointer
     * described by its report descriptor (HID-7). Others are skipped. */
    int used = 0;
    devices[slot].name = 0;
    for (int c = 0; c < count; c++) {
        struct interface *f = &found[c];
        int kind = 0;
        if (f->subclass == SUBCLASS_BOOT && f->protocol == PROTOCOL_KEYBOARD) {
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
        kprintf("usbdbg: port %d channel %d: interface %d, kind %d, endpoint %d, packet %d, "
                "interval %d, burst %d\n",
                port, c, f->number, kind, f->endpoint, f->max_packet, f->interval, f->burst);
#endif
    }
    for (int c = XHCI_CHANNELS - 1; c >= 0; c--) { /* the first channel names the device */
        int kind = c < count ? devices[slot].channels[c].kind : 0;
        if (kind == HID_KEYBOARD) {
            devices[slot].name = "keyboard";
        } else if (kind == HID_MOUSE || (kind == HID_POINTER && devices[slot].channels[c].layout.relative)) {
            devices[slot].name = "mouse";
        } else if (kind == HID_POINTER) {
            devices[slot].name = "tablet";
        }
    }
    if (!used) {
        kprintf("usb: unsupported device 0x%04x:0x%04x (class %d) on port %d\n", vendor, product,
                device_class ? device_class : first_class, port);
        devices[slot].name = 0;
        return -1;
    }

    if (xhci_control(slot, TO_DEVICE, SET_CONFIGURATION, (uint16_t)configuration, 0, 0) != 0) {
        devices[slot].name = 0;
        return failed(port, "it refused its configuration");
    }
    for (int c = 0; c < count; c++) {
        int kind = devices[slot].channels[c].kind;
        uint16_t interface = (uint16_t)found[c].number;
        if (!kind) {
            continue;
        }
        if (kind != HID_POINTER) {
            xhci_control(slot, CLASS_TO_INTERFACE, SET_PROTOCOL, 0, interface, 0); /* boot */
        }
        xhci_control(slot, CLASS_TO_INTERFACE, SET_IDLE, 0, interface, 0); /* may stall: fine */
        if (xhci_configure_interrupt_in(slot, c, found[c].endpoint, speed, found[c].max_packet,
                                        found[c].interval, found[c].burst) != 0) {
            devices[slot].name = 0;
            return failed(port, "can't set up its endpoint");
        }
    }

    devices[slot].port = port;
    devices[slot].failures = 0;
    for (int c = 0; c < count; c++) {
        int kind = devices[slot].channels[c].kind;
        int size = found[c].max_packet < XHCI_REPORT_SIZE ? found[c].max_packet : XHCI_REPORT_SIZE;
        devices[slot].channels[c].report_size = size;
        if (kind) {
            hid_attach(kind);
            xhci_request_report(slot, c, size);
        }
    }
    kprintf("usb: %s on port %d\n", devices[slot].name, port);
    return 0;
}

static void attach(int port)
{
    port_in_use[port] = 1;
    xhci_port_clear_changes(port); /* we've seen this connection: don't report it again */
    if (xhci_port_reset(port) != 0) {
        failed(port, "the port didn't reset");
        return;
    }
    int slot = xhci_enable_slot();
    if (slot < 0) {
        failed(port, "no free slot");
        return;
    }
    if (set_up_device(slot, port, xhci_port_speed(port)) != 0) {
        xhci_disable_slot(slot);
    }
}

static void detach(int port)
{
    port_in_use[port] = 0;
    for (int slot = 1; slot <= XHCI_MAX_SLOTS; slot++) {
        if (devices[slot].name && devices[slot].port == port) {
            kprintf("usb: %s removed from port %d\n", devices[slot].name, port);
            for (int c = 0; c < XHCI_CHANNELS; c++) {
                if (devices[slot].channels[c].kind) {
                    hid_detach(devices[slot].channels[c].kind);
                    devices[slot].channels[c].kind = 0;
                }
            }
            devices[slot].name = 0;
            xhci_disable_slot(slot);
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
            attach(port);
            found = 1;
        }
    }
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
        kprintf("usb: %s on port %d: a report failed (code %d)\n", devices[slot].name,
                devices[slot].port, -length);
        restart_channels |= 1u << (slot * XHCI_CHANNELS + channel);
        return;
    }
    devices[slot].failures = 0;
#ifdef USB_DEBUG
    dump(channel ? "report on channel 1" : "report on channel 0", devices[slot].port,
         xhci_report(slot, channel), length);
#endif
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
        kprintf("usb: %s on port %d: giving up on it\n", devices[slot].name, devices[slot].port);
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
            console_start_line(); /* the shell may be waiting after its "> " */
            detach(port);
        }
        if (connected && !port_in_use[port]) {
            console_start_line();
            attach(port);
        }
    }
    while (restart_channels) {
        int bit = __builtin_ctz(restart_channels);
        restart_channels &= ~(1u << bit);
        restart(bit / XHCI_CHANNELS, bit % XHCI_CHANNELS);
    }
}
