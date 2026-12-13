//! usb.rs — how a USB device introduces itself (PRD 0010 USB-2, USB-3, USB-5, USB-6, USB-8)
//!
//! The kernel calls three functions here, in order: `find_controller()` at
//! boot, before the MMU is on (it reads PCI configuration space and adds the
//! controller's registers to the page tables); `init()` once the MMU is on;
//! then `poll()` whenever it waits for input.
//!
//! When something is plugged into a port, the controller notices and tells
//! us (a port event, drivers/xhci.rs). Then we "enumerate" the device:
//!
//! ```text
//! 1. reset the port; read the device's speed
//! 2. Enable Slot: the controller makes a record for the device
//! 3. Address Device: the device gets its USB address
//! 4. GET_DESCRIPTOR(device): "who are you?" (vendor, product, class,
//!    and how big its control packets are)
//! 5. GET_DESCRIPTOR(configuration): "what can you do?" A list of
//!    interfaces (each with a class: 3 = HID, keyboards and mice) and their
//!    endpoints (the channels data flows through)
//! 6. SET_CONFIGURATION: "do that, please"
//! 7. for a keyboard or mouse: switch it to the simple "boot protocol"
//!    reports, set up its interrupt-IN endpoint, and ask for the first report
//! ```
//!
//! Descriptors come from the device, so they're checked as they're read: a
//! broken device can't make the kernel read past its buffer (USB-3). (In Rust
//! a slice index out of range would stop the kernel with a panic instead of
//! reading past it; the checks keep it from getting that far.)
//!
//! Unplugging is noticed the same way: a port event, no device any more, and
//! we give its slot back (USB-5). The controller queues events in memory, so
//! polling (no interrupts) never loses one, it only notices it a bit later.
//!
//! Hubs (USB-4) are devices too, with ports of their own. We switch their
//! ports on, and they tell us which port changed through their own
//! interrupt endpoint (a bitmap: bit 3 = "something happened on port 3").
//! For each, we ask the hub for that port's status, reset the port through
//! the hub, and enumerate what's there just like above. A device behind
//! hubs is named by the way down: "port 1.3.2" is port 2 of the hub on port
//! 3 of the hub on the controller's port 1. On the Pi, every USB-A socket is
//! behind such a hub.
//!
//! Read next: drivers/hid.rs, which turns reports into keys and pointer moves.
//! Reference: USB 2.0 specification, chapter 9 (requests and descriptors) and
//!            chapter 11 (hubs); USB 3.2, section 9.6.7 (SuperSpeed endpoint
//!            companion).

use core::fmt;

use crate::console;
use crate::cpu::mmu::{self, RegionKind};
use crate::drivers::hid::{self, Kind, Layout};
use crate::drivers::pci;
use crate::drivers::timer::pause_ms;
use crate::drivers::xhci::{
    self, BUFFER_SIZE, CHANNELS, MAX_SLOTS, Place, REPORT_SIZE, SPEED_FULL, SPEED_HIGH, SPEED_LOW,
    SPEED_SUPER,
};
use crate::lib::global::Global;

const MAX_PORTS: u32 = 31; // port numbers fit in one 32-bit "pending" mask
const MAX_FAILURES: u32 = 3; // reports failing in a row before we give up on a device
const XHCI_REGISTERS_SIZE: u64 = 64 * 1024; // enough of BAR0 to cover every register

// USB requests (USB 2.0, tables 9-2 to 9-5; HID 1.11, section 7.2).
const TO_HOST: u8 = 0x80; // request type: device to host, standard, to the device
const TO_HOST_INTERFACE: u8 = 0x81; // ...addressed to an interface
const TO_DEVICE: u8 = 0x00;
const CLASS_TO_INTERFACE: u8 = 0x21; // host to device, class request, to an interface
const GET_DESCRIPTOR: u8 = 6;
const SET_CONFIGURATION: u8 = 9;
const SET_IDLE: u8 = 0x0a; // HID: only report changes
const SET_PROTOCOL: u8 = 0x0b; // HID: 0 = boot protocol
const DESCRIPTOR_DEVICE: u8 = 1;
const DESCRIPTOR_CONFIG: u8 = 2;
const DESCRIPTOR_INTERFACE: u8 = 4;
const DESCRIPTOR_ENDPOINT: u8 = 5;
const DESCRIPTOR_HID: u8 = 0x21;
const DESCRIPTOR_REPORT: u8 = 0x22;
const DESCRIPTOR_COMPANION: u8 = 0x30; // SuperSpeed endpoint companion
const DEVICE_DESCRIPTOR_SIZE: u16 = 18;
const CONFIG_HEADER_SIZE: usize = 9;
const FIRST_PACKET: u16 = 8; // read this much first: enough to learn the packet size
const CLASS_HID: u8 = 3;
const SUBCLASS_BOOT: u8 = 1;
const PROTOCOL_KEYBOARD: u8 = 1;
const PROTOCOL_MOUSE: u8 = 2;
const ENDPOINT_IN: u8 = 0x80;
const ENDPOINT_NUMBER: u8 = 0x0f;
const ENDPOINT_INTERRUPT: u8 = 3;
const ENDPOINT_TYPE_MASK: u8 = 3;
const PACKET_SIZE_MASK: u32 = 0x7ff;
const SUPER_PACKET: u32 = 512; // endpoint 0's packet size to start with, by speed
const HIGH_PACKET: u32 = 64;
const SLOW_PACKET: u32 = 8;

// Hubs (USB 2.0, chapter 11.24): class requests to the hub or one of its ports.
const CLASS_HUB: u8 = 9;
const HUB_TO_HOST: u8 = 0xa0; // class request, device to host, to the hub
const PORT_TO_HOST: u8 = 0xa3; // ...to one of its ports
const TO_PORT: u8 = 0x23; // class request, host to device, to a port
const GET_STATUS: u8 = 0;
const CLEAR_FEATURE: u8 = 1;
const SET_FEATURE: u8 = 3;
const DESCRIPTOR_HUB: u8 = 0x29;
const HUB_DESCRIPTOR_SIZE: u16 = 7; // up to the power-on time: all we read
const PORT_STATUS_SIZE: u16 = 4; // wPortStatus, then wPortChange
const FEATURE_RESET: u16 = 4; // port features (table 11-17)
const FEATURE_POWER: u16 = 8;
const FEATURE_C_CONNECTION: u16 = 16; // "C_": clear the "it changed" bit
const FEATURE_C_RESET: u16 = 20;
const STATUS_CONNECTED: u32 = 1 << 0; // wPortStatus (table 11-21)
const STATUS_ENABLED: u32 = 1 << 1;
const STATUS_LOW_SPEED: u32 = 1 << 9;
const STATUS_HIGH_SPEED: u32 = 1 << 10;
const CHANGE_CONNECTION: u32 = 1 << 0; // wPortChange (table 11-22)
const CHANGE_RESET: u32 = 1 << 4;
const MAX_HUB_PORTS: u8 = 15; // a hub port is 4 bits in a route string
const HUBS_DEEP: u32 = 3; // hubs in a chain: the Pi's own, plus two (D4)
const RESET_TRIES: u32 = 50; // 10 ms apart: a port reset takes 10-20 ms
const RECOVERY_MS: u64 = 10; // after a reset, before talking to the device (TRSTRCY)

/// What we learned from a configuration descriptor about one of its HID (or
/// hub) interfaces with an interrupt-IN endpoint.
#[derive(Clone, Copy)]
struct Interface {
    number: u8,
    class: u8,
    subclass: u8,
    protocol: u8,
    endpoint: u32, // 0: none found
    max_packet: u32,
    interval: u32,
    burst: u32,
    report_length: usize, // HID: its report descriptor's size
}

const NO_INTERFACE: Interface = Interface { number: 0, class: 0, subclass: 0, protocol: 0,
    endpoint: 0, max_packet: 0, interval: 0, burst: 0, report_length: 0 };

/// Each HID interface we use is one "channel": Parallels' pointer, for
/// example, has an absolute one and a relative one. A hub's only channel is
/// its "ports changed" endpoint.
#[derive(Clone, Copy)]
struct Channel {
    kind: Option<Kind>, // None: channel not used
    report_size: u32,
    layout: Layout, // a Kind::Pointer: where its fields are
}

/// A device in use.
#[derive(Clone, Copy)]
struct Device {
    name: Option<&'static str>, // "keyboard", "mouse", "tablet", "hub"; None: slot not in use
    place: Place,
    depth: u32,       // how many hubs it's behind
    failures: u32,    // reports failed in a row
    hub_ports: u32,   // a hub: how many ports it has; 0: not a hub
    hub_in_use: u32,  // its ports with something on them dealt with, one bit each
    hub_changes: u32, // its ports with news
    channels: [Channel; CHANNELS],
}

const NO_CHANNEL: Channel = Channel { kind: None, report_size: 0, layout: Layout::NONE };
const NO_DEVICE: Device = Device { name: None, place: Place::on_port(0), depth: 0, failures: 0,
    hub_ports: 0, hub_in_use: 0, hub_changes: 0, channels: [NO_CHANNEL; CHANNELS] };

struct Usb {
    devices: [Device; MAX_SLOTS + 1], // by slot ID; 0 unused
    restart_channels: u32, // channels whose last report failed: bit slot*2+channel
    port_count: u32,
    port_in_use: u32,   // controller ports with something on them dealt with, one bit each
    pending_ports: u32, // ports with news, one bit each
    pending_hubs: u32,  // hubs (by slot) with ports with news
}

static USB: Global<Usb> = Global::new(Usb {
    devices: [NO_DEVICE; MAX_SLOTS + 1],
    restart_channels: 0,
    port_count: 0,
    port_in_use: 0,
    pending_ports: 0,
    pending_hubs: 0,
});

/// The controller find_controller found, or why there's none (None: no PCIe).
static CONTROLLER: Global<Result<pci::Device, Option<&'static str>>> = Global::new(Err(None));

/// Take the lowest bit that's set out of `bits`, and say which it was.
fn take_lowest(bits: &mut u32) -> Option<u32> {
    let bit = (*bits != 0).then(|| bits.trailing_zeros())?;
    *bits &= !(1 << bit);
    Some(bit)
}

/// The 16-bit little-endian number at `at`.
fn little16(bytes: &[u8], at: usize) -> u32 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]]) as u32
}

fn get_descriptor(slot: usize, kind: u8, length: u16) -> Result<(), ()> {
    xhci::control(slot, TO_HOST, GET_DESCRIPTOR, (kind as u16) << 8, 0, length)
}

/// A place as people read it: "5", or "1.3.2" behind hubs (the controller's
/// port, then the hub port at each step down, the way Linux writes it).
impl fmt::Display for Place {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}", self.port)?;
        let mut route = self.route;
        while route != 0 {
            write!(f, ".{}", route & 0xf)?;
            route >>= 4;
        }
        Ok(())
    }
}

/// Print why a device couldn't be set up.
fn failed(place: &Place, what: &str) {
    kprint!("usb: device on port {}: {}\n", place, what);
}

/// Walk the configuration descriptor: a list of [length, type, ...] records.
/// Returns its HID (and hub) interfaces that have an interrupt-IN endpoint,
/// how many, and the first interface's class (-1 if none); None if a record
/// doesn't fit (a broken device).
fn parse_configuration(d: &[u8]) -> Option<([Interface; CHANNELS], usize, i32)> {
    let mut current = NO_INTERFACE;
    let mut found = [NO_INTERFACE; CHANNELS];
    let (mut count, mut companion_next, mut first_class) = (0, false, -1);
    let mut i = 0;
    while i < d.len() {
        let length = d[i] as usize;
        if length < 2 || i + length > d.len() {
            return None; // a record that doesn't fit: the device is broken
        }
        let r = &d[i..i + length];
        i += length;
        match r[1] {
            DESCRIPTOR_INTERFACE if length >= 9 => {
                current = Interface { number: r[2], class: r[5], subclass: r[6], protocol: r[7],
                                      ..NO_INTERFACE };
                if first_class < 0 {
                    first_class = r[5] as i32;
                }
            }
            DESCRIPTOR_HID if length >= 9 => current.report_length = little16(r, 7) as usize,
            DESCRIPTOR_ENDPOINT if length >= 7 && count < CHANNELS
                && (current.class == CLASS_HID || current.class == CLASS_HUB)
                && current.endpoint == 0 && r[2] & ENDPOINT_IN != 0
                && r[3] & ENDPOINT_TYPE_MASK == ENDPOINT_INTERRUPT => {
                current.endpoint = (r[2] & ENDPOINT_NUMBER) as u32;
                current.max_packet = little16(r, 4) & PACKET_SIZE_MASK;
                current.interval = r[6] as u32;
                found[count] = current;
                count += 1;
                companion_next = true;
                continue;
            }
            DESCRIPTOR_COMPANION if length >= 3 && companion_next => {
                found[count - 1].burst = r[2] as u32; // USB-8: packets per interval, minus 1
            }
            _ => {}
        }
        companion_next = false;
    }
    Some((found, count, first_class))
}

/// USB_DEBUG=1 builds (see the Makefile) print what devices tell us, for
/// finding out how a new machine's devices behave. Off in normal builds.
#[cfg(usb_debug)]
fn dump(what: &str, port: u32, bytes: &[u8]) {
    kprint!("usbdbg: port {} {} ({} bytes):", port, what, bytes.len());
    for (i, byte) in bytes.iter().enumerate() {
        kprint!("{}{:02x}", if i % 32 != 0 { " " } else { "\n  " }, byte);
    }
    kprint!("\n");
}

/// Every HID interface's report descriptor: the layout of its reports.
#[cfg(usb_debug)]
fn dump_report_descriptors(slot: usize, port: u32, config: &[u8]) {
    let mut interface = -1;
    let mut i = 0;
    while i + 1 < config.len() && config[i] >= 2 {
        if config[i + 1] == DESCRIPTOR_INTERFACE {
            interface = config.get(i + 2).map_or(0, |&number| number as i32);
        } else if config[i + 1] == DESCRIPTOR_HID && i + 8 < config.len() {
            let length = (little16(config, i + 7) as usize).min(BUFFER_SIZE);
            if xhci::control(slot, TO_HOST_INTERFACE, GET_DESCRIPTOR, (DESCRIPTOR_REPORT as u16) << 8,
                             interface as u16, length as u16).is_ok() {
                kprint!("usbdbg: port {} interface {} is HID\n", port, interface);
                dump("report descriptor", port, &xhci::buffer(slot)[..length]);
            }
        }
        i += config[i] as usize;
    }
}

/// A hub: read how many ports it has (and, if high speed, how long its TT
/// needs between transactions), and tell the controller. Returns how long
/// its ports take to power on, in ms.
fn read_hub_descriptor(slot: usize, device: &mut Device) -> Option<u64> {
    xhci::control(slot, HUB_TO_HOST, GET_DESCRIPTOR, (DESCRIPTOR_HUB as u16) << 8, 0,
                  HUB_DESCRIPTOR_SIZE).ok()?;
    let d = xhci::buffer(slot);
    if d[0] < HUB_DESCRIPTOR_SIZE as u8 || d[2] == 0 {
        return None;
    }
    device.hub_ports = d[2].min(MAX_HUB_PORTS) as u32;
    let think_time = if device.place.speed == SPEED_HIGH { (d[3] as u32 >> 5) & 3 } else { 0 };
    xhci::set_hub(slot, device.hub_ports, think_time);
    Some(d[5] as u64 * 2) // "power on to power good", in 2 ms units
}

/// Steps 3 to 7 above, for the device in `slot`. Ok if it's now in use; Err
/// with what to say about it (None: already said).
fn set_up_device(slot: usize, place: &Place, depth: u32) -> Result<(), Option<&'static str>> {
    let speed = place.speed;
    let max_packet = match speed {
        SPEED_SUPER => SUPER_PACKET,
        SPEED_HIGH => HIGH_PACKET,
        _ => SLOW_PACKET,
    };
    let mut device = Device { place: *place, depth, ..NO_DEVICE };
    xhci::address_device(slot, place, max_packet).map_err(|()| Some("it didn't take an address"))?;
    // The first 8 bytes tell endpoint 0's real packet size (for SuperSpeed,
    // as a power of two). Full-speed devices may use 8, 16, 32 or 64.
    get_descriptor(slot, DESCRIPTOR_DEVICE, FIRST_PACKET).map_err(|()| Some("no device descriptor"))?;
    let size = xhci::buffer(slot)[7];
    let real_packet = if speed == SPEED_SUPER { 1 << (size & 0xf) } else { size as u32 };
    if real_packet != max_packet {
        xhci::set_max_packet(slot, real_packet).map_err(|()| Some("can't use its packet size"))?;
    }
    get_descriptor(slot, DESCRIPTOR_DEVICE, DEVICE_DESCRIPTOR_SIZE)
        .map_err(|()| Some("no device descriptor"))?;
    let buffer = xhci::buffer(slot);
    let (vendor, product, device_class) = (little16(buffer, 8), little16(buffer, 10), buffer[4]);

    get_descriptor(slot, DESCRIPTOR_CONFIG, CONFIG_HEADER_SIZE as u16)
        .map_err(|()| Some("no configuration descriptor"))?;
    let total = (little16(xhci::buffer(slot), 2) as usize).min(BUFFER_SIZE); // bounded (USB-3)
    if total < CONFIG_HEADER_SIZE || get_descriptor(slot, DESCRIPTOR_CONFIG, total as u16).is_err() {
        return Err(Some("no configuration descriptor"));
    }
    #[cfg(kernel_test = "baddesc")]
    {
        xhci::buffer(slot)[CONFIG_HEADER_SIZE] = 0xee; // test build (TST-22): a record longer than the rest
    }
    let config = xhci::buffer(slot);
    let (found, count, first_class) =
        parse_configuration(&config[..total]).ok_or(Some("broken configuration descriptor"))?;
    let configuration = config[5];
    #[cfg(usb_debug)]
    {
        let mut copy = [0; BUFFER_SIZE]; // the buffer is used again below
        copy[..total].copy_from_slice(&config[..total]);
        kprint!("usbdbg: port {} speed {} device {:04x}:{:04x} class {}, endpoint 0 packet {}\n",
                place, speed, vendor, product, device_class, real_packet);
        dump("configuration", place.port, &copy[..total]);
        dump_report_descriptors(slot, place.port, &copy[..total]);
    }

    // What each interface is: a hub (USB 2 only: a USB 3 hub also shows up
    // as a USB 2 hub, on the USB 2 side of the same socket), a boot keyboard
    // or mouse, or a pointer described by its report descriptor (HID-7).
    // Others are skipped.
    for (c, f) in found[..count].iter().enumerate() {
        let channel = &mut device.channels[c];
        channel.kind = if f.class == CLASS_HUB {
            (speed != SPEED_SUPER).then_some(Kind::Hub)
        } else if f.subclass == SUBCLASS_BOOT && f.protocol == PROTOCOL_KEYBOARD {
            Some(Kind::Keyboard)
        } else if f.subclass == SUBCLASS_BOOT && f.protocol == PROTOCOL_MOUSE {
            Some(Kind::Mouse)
        } else if f.report_length > 0 {
            let length = f.report_length.min(BUFFER_SIZE);
            xhci::control(slot, TO_HOST_INTERFACE, GET_DESCRIPTOR, (DESCRIPTOR_REPORT as u16) << 8,
                          f.number as u16, length as u16).ok()
                .and_then(|()| hid::parse_pointer(&xhci::buffer(slot)[..length]))
                .map(|layout| {
                    channel.layout = layout;
                    Kind::Pointer
                })
        } else {
            None
        };
        #[cfg(usb_debug)]
        kprint!("usbdbg: port {} channel {}: interface {}, kind {}, endpoint {}, packet {}, \
                 interval {}, burst {}\n",
                place, c, f.number, channel.kind.map_or(0, |kind| kind as u32), f.endpoint,
                f.max_packet, f.interval, f.burst);
    }
    // Its name says everything it has: many mice have a keyboard interface
    // too (for extra buttons), so they're a "keyboard and mouse". A pointer
    // is a "mouse" if it moves by steps, a "tablet" if it says where it is.
    let mut keyboard = false;
    let mut pointer = None;
    for channel in &device.channels[..count] {
        match channel.kind {
            Some(Kind::Hub) => device.name = Some("hub"),
            Some(Kind::Keyboard) => keyboard = true,
            Some(kind) if pointer.is_none() => {
                let relative = kind == Kind::Mouse || channel.layout.relative;
                pointer = Some(if relative { "mouse" } else { "tablet" });
            }
            _ => {}
        }
    }
    if keyboard {
        device.name = Some(match pointer {
            None => "keyboard",
            Some("mouse") => "keyboard and mouse",
            Some(_) => "keyboard and tablet",
        });
    } else if pointer.is_some() {
        device.name = pointer;
    }
    if device.channels.iter().all(|channel| channel.kind.is_none()) {
        let class = if device_class != 0 { device_class as i32 } else { first_class };
        kprint!("usb: unsupported device 0x{:04x}:0x{:04x} (class {}) on port {}\n", vendor, product,
                class, place);
        return Err(None);
    }
    if found[0].class == CLASS_HUB && depth >= HUBS_DEEP {
        kprint!("usb: hub too deep on port {}, skipped\n", place); // D4
        return Err(None);
    }

    xhci::control(slot, TO_DEVICE, SET_CONFIGURATION, configuration as u16, 0, 0)
        .map_err(|()| Some("it refused its configuration"))?;
    let mut power_ms = 0;
    for (c, f) in found[..count].iter().enumerate() {
        let interface = f.number as u16;
        match device.channels[c].kind {
            Some(Kind::Hub) => {
                // Before its endpoint: see xhci::set_hub.
                power_ms = read_hub_descriptor(slot, &mut device).ok_or(Some("no hub descriptor"))?;
            }
            Some(kind) => {
                if kind != Kind::Pointer {
                    let _ = xhci::control(slot, CLASS_TO_INTERFACE, SET_PROTOCOL, 0, interface, 0); // boot
                }
                let _ = xhci::control(slot, CLASS_TO_INTERFACE, SET_IDLE, 0, interface, 0); // may stall
            }
            None => continue,
        }
        xhci::configure_interrupt_in(slot, c, f.endpoint, f.max_packet, f.interval, f.burst)
            .map_err(|()| Some("can't set up its endpoint"))?;
    }

    // In use from here on: its reports may come in from now.
    for (c, f) in found[..count].iter().enumerate() {
        device.channels[c].report_size = f.max_packet.min(REPORT_SIZE as u32);
    }
    USB.with(|usb| usb.devices[slot] = device);
    for (c, channel) in device.channels[..count].iter().enumerate() {
        if let Some(kind) = channel.kind {
            if kind != Kind::Hub {
                hid::attach(kind);
            }
            xhci::request_report(slot, c, channel.report_size);
        }
    }
    if device.hub_ports == 0 {
        kprint!("usb: {} on port {}\n", device.name.unwrap_or_default(), place);
        return Ok(());
    }
    // A hub: switch its ports on, then look at every one of them (in
    // handle_hubs()), as if each had just told us something changed.
    kprint!("usb: hub with {} ports on port {}\n", device.hub_ports, place);
    for port in 1..=device.hub_ports {
        let _ = xhci::control(slot, TO_PORT, SET_FEATURE, FEATURE_POWER, port as u16, 0);
    }
    pause_ms(power_ms);
    USB.with(|usb| {
        usb.devices[slot].hub_in_use = 0;
        usb.devices[slot].hub_changes = ((1 << device.hub_ports) - 1) << 1; // bits 1..ports
        usb.pending_hubs |= 1 << slot;
    });
    Ok(())
}

/// Enumerate the device at `place`, whose port has just been reset.
fn attach(place: &Place, depth: u32) {
    let Some(slot) = xhci::enable_slot() else {
        return failed(place, "no free slot");
    };
    if let Err(problem) = set_up_device(slot, place, depth) {
        if let Some(what) = problem {
            failed(place, what);
        }
        xhci::disable_slot(slot);
    }
}

/// A device on one of the controller's own ports.
fn attach_to_controller(port: u32) {
    let place = Place::on_port(port);
    USB.with(|usb| usb.port_in_use |= 1 << port);
    xhci::port_clear_changes(port); // we've seen this connection: don't report it again
    if xhci::port_reset(port).is_err() {
        return failed(&place, "the port didn't reset");
    }
    attach(&Place { speed: xhci::port_speed(port), ..place }, 0);
}

/// The device at `place` is gone, and with it, if it was a hub, everything
/// behind it: every device whose way down starts with the same steps.
fn detach(place: &Place, depth: u32) {
    let steps = (1u32 << (4 * depth)) - 1; // the route's first `depth` hub ports
    for slot in 1..=MAX_SLOTS {
        let gone = USB.with(|usb| {
            let device = usb.devices[slot];
            let p = device.place;
            if device.name.is_none() || p.port != place.port || device.depth < depth
                || p.route & steps != place.route {
                return None;
            }
            usb.devices[slot] = NO_DEVICE;
            Some(device)
        });
        let Some(device) = gone else { continue };
        kprint!("usb: {} removed from port {}\n", device.name.unwrap_or_default(), device.place);
        for channel in device.channels {
            if let Some(kind) = channel.kind
                && kind != Kind::Hub {
                hid::detach(kind);
            }
        }
        xhci::disable_slot(slot);
    }
}

/// Reset port `port` of the hub in `hub`, through the hub, and learn the
/// speed of the device on it (into `child`).
fn reset_hub_port(hub: usize, port: u16, child: &mut Place) -> Result<(), ()> {
    let _ = xhci::control(hub, TO_PORT, SET_FEATURE, FEATURE_RESET, port, 0);
    for tries in 0.. {
        pause_ms(RECOVERY_MS);
        if xhci::control(hub, PORT_TO_HOST, GET_STATUS, 0, port, PORT_STATUS_SIZE).is_err()
            || tries == RESET_TRIES {
            return Err(());
        }
        if little16(xhci::buffer(hub), 2) & CHANGE_RESET != 0 {
            break;
        }
    }
    let state = little16(xhci::buffer(hub), 0);
    let _ = xhci::control(hub, TO_PORT, CLEAR_FEATURE, FEATURE_C_RESET, port, 0);
    if state & STATUS_ENABLED == 0 {
        return Err(());
    }
    child.speed = if state & STATUS_LOW_SPEED != 0 {
        SPEED_LOW
    } else if state & STATUS_HIGH_SPEED != 0 {
        SPEED_HIGH
    } else {
        SPEED_FULL
    };
    // A slow device right behind a high-speed hub: that hub translates for
    // it. Behind a full-speed hub it keeps the one that hub has, if any.
    if child.speed == SPEED_HIGH {
        (child.tt_slot, child.tt_port) = (0, 0);
    } else if USB.with(|usb| usb.devices[hub].place.speed) == SPEED_HIGH {
        (child.tt_slot, child.tt_port) = (hub as u32, port as u32);
    }
    pause_ms(RECOVERY_MS); // the device gets 10 ms to recover (USB 2.0, 7.1.7.5)
    Ok(())
}

/// Something changed on port `port` of the hub in `hub`: a device arrived or left.
fn hub_port_changed(hub: usize, port: u32) {
    if xhci::control(hub, PORT_TO_HOST, GET_STATUS, 0, port as u16, PORT_STATUS_SIZE).is_err() {
        return;
    }
    let status = xhci::buffer(hub);
    let (state, change) = (little16(status, 0), little16(status, 2));
    if change & CHANGE_CONNECTION != 0 {
        let _ = xhci::control(hub, TO_PORT, CLEAR_FEATURE, FEATURE_C_CONNECTION, port as u16, 0);
    }
    let (mut child, depth) = USB.with(|usb| (usb.devices[hub].place, usb.devices[hub].depth + 1));
    child.route |= port << (4 * (depth - 1)); // the hub's way down, one step further
    let bit = 1 << port;
    let in_use = || USB.with(|usb| usb.devices[hub].hub_in_use & bit != 0);
    if in_use() && (state & STATUS_CONNECTED == 0 || change & CHANGE_CONNECTION != 0) {
        USB.with(|usb| usb.devices[hub].hub_in_use &= !bit);
        console::start_line();
        detach(&child, depth);
    }
    if state & STATUS_CONNECTED != 0 && !in_use() {
        USB.with(|usb| usb.devices[hub].hub_in_use |= bit);
        console::start_line();
        if reset_hub_port(hub, port as u16, &mut child).is_err() {
            failed(&child, "the port didn't reset");
        } else {
            attach(&child, depth);
        }
    }
}

/// Every hub port with news. A hub set up here (a hub behind a hub) adds its
/// own ports to the list, so they're seen to in the same loop.
fn handle_hubs() {
    while let Some((hub, changes, ports)) = USB.with(|usb| {
        let hub = take_lowest(&mut usb.pending_hubs)? as usize;
        let device = &mut usb.devices[hub];
        Some((hub, core::mem::take(&mut device.hub_changes), device.hub_ports))
    }) {
        for port in (1..=ports).filter(|port| changes & 1 << port != 0) {
            hub_port_changed(hub, port);
        }
    }
}

/// At boot, before the MMU is on: find the controller on PCI Express, and
/// have its registers mapped.
pub fn find_controller() {
    let found = pci::find(pci::CLASS_XHCI);
    if let Ok(controller) = found {
        mmu::add_region(controller.bar0, XHCI_REGISTERS_SIZE, RegionKind::Device);
    }
    CONTROLLER.set(found);
}

/// Once the MMU is on: start the controller, and set up what's plugged in.
pub fn init() {
    let controller = match CONTROLLER.get() {
        Ok(controller) => controller,
        Err(problem) => {
            if let Some(problem) = problem {
                kprint!("usb: no USB controller ({})\n", problem);
            }
            return;
        }
    };
    let Some(port_count) = xhci::init(controller.bar0) else { return };
    kprint!("usb: controller {:04x}:{:04x} at {:02x}:{:02x}.{}, {} ports\n", controller.vendor_id,
            controller.device_id, controller.bus, controller.device, controller.function, port_count);
    let port_count = port_count.min(MAX_PORTS);
    USB.with(|usb| usb.port_count = port_count);
    let mut found = false;
    for port in (1..=port_count).filter(|&port| xhci::port_connected(port)) {
        attach_to_controller(port);
        found = true;
    }
    handle_hubs(); // the devices behind hubs found above
    if !found {
        kprint!("usb: no devices\n");
    }
}

/// Called by xhci::poll: a port changed. Seen to in poll(), not in the
/// middle of reading the controller's events.
pub fn port_changed(port: u32) {
    USB.with(|usb| {
        if port >= 1 && port <= usb.port_count {
            usb.pending_ports |= 1 << port;
        }
    });
}

/// Called by xhci::poll: an interrupt endpoint delivered a report of this
/// length, or failed with this completion code (xHCI 1.2, table 6-90).
pub fn report_received(slot: usize, channel: usize, result: Result<usize, u32>) {
    let device = USB.with(|usb| usb.devices[slot]);
    let (Some(name), Some(kind)) = (device.name, device.channels[channel].kind) else {
        return; // not ours any more
    };
    let length = match result {
        Ok(length) => length.min(REPORT_SIZE),
        Err(code) => {
            // The device or the controller had a problem (or it's being
            // unplugged). Say so, and restart it from poll: not from here,
            // we're in the middle of reading the controller's events.
            console::start_line();
            kprint!("usb: {} on port {}: a report failed (code {})\n", name, device.place, code);
            USB.with(|usb| usb.restart_channels |= 1 << (slot * CHANNELS + channel));
            return;
        }
    };
    USB.with(|usb| usb.devices[slot].failures = 0);
    let report = xhci::report(slot, channel);
    #[cfg(usb_debug)]
    dump(if channel != 0 { "report on channel 1" } else { "report on channel 0" }, device.place.port,
         &report[..length]);
    if kind == Kind::Hub {
        // A bitmap of the hub's ports with news (bit 0 is the hub itself).
        // They're looked at in poll: not here, in the middle of reading the
        // controller's events.
        let high = if length > 1 { (report[1] as u32) << 8 } else { 0 };
        USB.with(|usb| {
            usb.devices[slot].hub_changes |= (report[0] as u32 | high) & !1;
            usb.pending_hubs |= 1 << slot;
        });
    } else {
        hid::report(kind, &device.channels[channel].layout, &report[..length]);
    }
    xhci::request_report(slot, channel, device.channels[channel].report_size);
}

/// Get a channel whose report failed going again, unless it keeps failing.
fn restart(slot: usize, channel: usize) {
    let device = USB.with(|usb| {
        usb.devices[slot].failures += 1;
        usb.devices[slot]
    });
    let Some(name) = device.name.filter(|_| device.channels[channel].kind.is_some()) else {
        return; // unplugged meanwhile
    };
    if device.failures > MAX_FAILURES || xhci::restart_interrupt(slot, channel).is_err() {
        kprint!("usb: {} on port {}: giving up on it\n", name, device.place);
        return;
    }
    xhci::request_report(slot, channel, device.channels[channel].report_size);
}

/// Handle everything that happened: the controller's events, then ports and
/// hub ports with news, then channels to restart.
pub fn poll() {
    xhci::poll();
    while let Some(port) = USB.with(|usb| take_lowest(&mut usb.pending_ports)) {
        let reconnected = xhci::port_clear_changes(port);
        let connected = xhci::port_connected(port);
        #[cfg(usb_debug)]
        kprint!("usbdbg: port {} changed: connected {}, reconnected {}\n", port, connected as u32,
                reconnected as u32);
        let in_use = || USB.with(|usb| usb.port_in_use & 1 << port != 0);
        if in_use() && (!connected || reconnected) {
            USB.with(|usb| usb.port_in_use &= !(1 << port));
            console::start_line(); // the shell may be waiting after its "> "
            detach(&Place::on_port(port), 0);
        }
        if connected && !in_use() {
            console::start_line();
            attach_to_controller(port);
        }
    }
    handle_hubs();
    while let Some(bit) = USB.with(|usb| take_lowest(&mut usb.restart_channels)) {
        restart(bit as usize / CHANNELS, bit as usize % CHANNELS);
    }
}
