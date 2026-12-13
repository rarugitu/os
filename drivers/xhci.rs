//! xhci.rs — the USB 3 controller: registers, rings and contexts (PRD 0010 USB-1)
//!
//! An xHCI controller ("eXtensible Host Controller Interface", every USB 3
//! controller since about 2010) does the actual USB traffic by itself. We
//! talk to it mostly through memory, not registers:
//!
//! ```text
//! command ring   we write commands ("give me a slot", "address this
//!                device") as 16-byte TRBs ("transfer request blocks"),
//!                then ring a doorbell register
//! transfer rings one per endpoint: what to send to or ask from a device
//! event ring     the controller writes back what happened: "command done",
//!                "transfer done", "something changed on port 3"
//! contexts       the controller's notes about each device and endpoint,
//!                in memory we give it (the "device context base array")
//! ```
//!
//! A ring is an array of TRBs used round and round. Who owns a TRB is told
//! by its "cycle" bit: the producer writes TRBs with its current cycle value,
//! and flips that value every time it wraps around. So the consumer knows a
//! TRB is new when its cycle bit matches what it expects. The last TRB of our
//! rings is a "link" TRB pointing back to the start.
//!
//! ```text
//! command ring:  [cmd][cmd][   ][   ] ... [link -> start]
//!                  ^ written, cycle=1      ^ we flip our cycle here
//! ```
//!
//! This file knows the controller; drivers/usb.rs knows USB devices: what to
//! ask them, in which order. The `pub` items below are the line between them.
//! Ports and slots: a port is a socket on the controller (numbered from 1). A
//! slot is the controller's record of one attached device (also from 1),
//! handed out by `enable_slot`.
//!
//! Devices behind hubs (USB-4) aren't on a controller port themselves. The
//! controller finds them by their "route string": the hub port at each step
//! down from the controller's port, 4 bits each, the nearest hub first.
//!
//! ```text
//! controller port 1 ── hub ── its port 3 ── hub ── its port 2 ── keyboard
//! the keyboard's place: port 1, route 0x23 (Heniek writes it "port 1.3.2")
//! ```
//!
//! All the shared memory is in the kernel's .dma pages (linker.ld), mapped
//! uncached (cpu/mmu.rs), so the controller and the CPU always see the same
//! bytes. We reach it only by address, with volatile reads and writes, like
//! registers: the controller changes it behind the compiler's back. Heniek
//! doesn't use interrupts: `poll` reads the event ring whenever the kernel
//! waits for input. Every wait has a timeout (USB-1).
//!
//! Read next: drivers/usb.rs, which uses this to talk to devices.
//! Reference: eXtensible Host Controller Interface 1.2 (Intel), chapters 4 and 6.

use core::mem::{offset_of, size_of};

use crate::drivers::timer::{ms_from_now, passed, pause_ms};
use crate::drivers::usb;
use crate::lib::global::Global;
use crate::lib::mmio::Registers;

// Port speeds, as the controller reports them (xHCI 1.2, table 7-13).
pub const SPEED_FULL: u32 = 1; // USB 1.1, 12 Mb/s: most keyboards and mice
pub const SPEED_LOW: u32 = 2; // USB 1.1, 1.5 Mb/s
pub const SPEED_HIGH: u32 = 3; // USB 2.0, 480 Mb/s
pub const SPEED_SUPER: u32 = 4; // USB 3, 5 Gb/s: Parallels' keyboard and mouse (USB-8)

pub const MAX_SLOTS: usize = 8; // devices at once
pub const BUFFER_SIZE: usize = 512; // per slot, for descriptors
pub const REPORT_SIZE: usize = 64; // per channel, for interrupt reports
pub const CHANNELS: usize = 2; // interrupt endpoints per device: one per HID interface

/// Where a device is (xHCI 1.2, section 4.3.3 and the slot context, 6.2.2). A
/// low- or full-speed device behind a high-speed hub also names that hub's
/// slot and port: the hub's "transaction translator" (TT) speaks the slow
/// speeds on its behalf, and the controller must know which one it is.
#[derive(Clone, Copy)]
pub struct Place {
    pub port: u32,  // the controller's port it hangs off, directly or through hubs
    pub route: u32, // hub ports on the way down, 4 bits each; 0: right on the port
    pub speed: u32, // SPEED_...
    pub tt_slot: u32, // its transaction translator; 0: none needed
    pub tt_port: u32,
}

impl Place {
    /// Right on the controller's port `port`, speed not known yet.
    pub const fn on_port(port: u32) -> Place {
        Place { port, route: 0, speed: 0, tt_slot: 0, tt_port: 0 }
    }
}

// ---- Registers (xHCI 1.2, chapter 5) ----------------------------------
// Capability registers, at the start of BAR0.
const CAP_LENGTH: u64 = 0x00; // byte: where the operational registers start
const CAP_HCSPARAMS1: u64 = 0x04; // slots (7:0) and ports (31:24)
const CAP_HCSPARAMS2: u64 = 0x08; // scratchpad buffers needed (31:27 low, 25:21 high)
const CAP_HCCPARAMS1: u64 = 0x10; // context size (bit 2), extended capabilities (31:16)
const CAP_DBOFF: u64 = 0x14; // where the doorbells are
const CAP_RTSOFF: u64 = 0x18; // where the runtime registers are
// Operational registers.
const OP_USBCMD: u64 = 0x00;
const OP_USBSTS: u64 = 0x04;
const OP_CRCR: u64 = 0x18; // command ring address
const OP_DCBAAP: u64 = 0x30; // device context base array address
const OP_CONFIG: u64 = 0x38; // how many slots we use
const OP_PORTSC: u64 = 0x400; // port 1's status and control; then every 0x10 bytes
const PORT_STRIDE: u64 = 0x10;
const USBCMD_RUN: u32 = 1 << 0;
const USBCMD_RESET: u32 = 1 << 1;
const USBSTS_HALTED: u32 = 1 << 0;
const USBSTS_NOT_READY: u32 = 1 << 11;
// Interrupter 0, in the runtime registers: where the event ring is.
const RT_ERSTSZ: u64 = 0x28; // event ring segment table: how many entries
const RT_ERSTBA: u64 = 0x30; // ...and its address
const RT_ERDP: u64 = 0x38; // how far we've read the event ring
const ERDP_BUSY: u64 = 1 << 3; // "event handler busy": written as 1 to clear it
const RTSOFF_MASK: u32 = 0x1f; // the low bits of these offsets aren't part of them
const DBOFF_MASK: u32 = 0x3;
// PORTSC bits.
const PORT_CONNECTED: u32 = 1 << 0;
const PORT_ENABLED: u32 = 1 << 1;
const PORT_RESET: u32 = 1 << 4;
const PORT_POWER: u32 = 1 << 9;
const PORT_SPEED_SHIFT: u32 = 10;
const PORT_SPEED_MASK: u32 = 0xf;
const PORT_CHANGES: u32 = 0x00fe_0000; // "something changed" bits 17-23: write 1 to clear
// The bits to write back as they are: read-only ones, and the ones that keep
// a setting, port power (bit 9) above all. Leaving power out switches the
// port off on every write, on controllers that let us switch it (the Pi's
// VL805; QEMU's and Parallels' keep power on whatever we write). Not in it:
// "enabled" (writing 1 disables the port), reset, and the change bits.
const PORT_PRESERVE: u32 = 0x4f00_ffe9;
const PORT_CONNECT_CHANGE: u32 = 1 << 17;
const PORT_RESET_CHANGE: u32 = 1 << 21;
// The "USB legacy support" extended capability (USB-7, xHCI 4.22.1).
const CAP_ID_LEGACY: u32 = 1;
const CAP_ID_MASK: u32 = 0xff;
const LEGACY_BIOS_OWNED: u32 = 1 << 16;
const LEGACY_OS_OWNED_BYTE: u64 = 3; // write 1 to this byte: "the OS wants it"
const CONTEXT_64_BYTES: u32 = 1 << 2;

// ---- TRBs (xHCI 1.2, section 6.4) --------------------------------------
const TRB_TYPE_SHIFT: u32 = 10;
const TRB_TYPE_MASK: u32 = 0x3f;
const TRB_NORMAL: u32 = 1;
const TRB_SETUP: u32 = 2;
const TRB_DATA: u32 = 3;
const TRB_STATUS: u32 = 4;
const TRB_LINK: u32 = 6;
const TRB_ENABLE_SLOT: u32 = 9;
const TRB_DISABLE_SLOT: u32 = 10;
const TRB_ADDRESS_DEVICE: u32 = 11;
const TRB_CONFIGURE_EP: u32 = 12;
const TRB_EVALUATE: u32 = 13;
const TRB_RESET_ENDPOINT: u32 = 14;
const TRB_STOP_ENDPOINT: u32 = 15;
const TRB_SET_DEQUEUE: u32 = 16;
const TRB_TRANSFER_EVENT: u32 = 32;
const TRB_COMMAND_EVENT: u32 = 33;
const TRB_PORT_EVENT: u32 = 34;
const TRB_CYCLE: u32 = 1 << 0;
const TRB_TOGGLE_CYCLE: u32 = 1 << 1; // link TRB: flip the cycle bit here
const TRB_SHORT_OK: u32 = 1 << 2; // "interrupt on short packet"
const TRB_IOC: u32 = 1 << 5; // "interrupt on completion": write an event
const TRB_IMMEDIATE: u32 = 1 << 6; // the data is in the TRB itself (setup packets)
const TRB_DIR_IN: u32 = 1 << 16;
const SETUP_NO_DATA: u32 = 0; // setup TRB "transfer type" (bits 17:16)
const SETUP_OUT: u32 = 2;
const SETUP_IN: u32 = 3;
const SETUP_TRANSFER_SHIFT: u32 = 16;
const SETUP_PACKET_SIZE: u32 = 8;
const REQUEST_TYPE_IN: u8 = 0x80; // a request whose data goes to the host
const SLOT_SHIFT: u32 = 24; // where a slot ID sits in a TRB's control word
const ENDPOINT_SHIFT: u32 = 16; // ...and an endpoint's device context index
const ENDPOINT_MASK: u32 = 0x1f;
const PORT_ID_SHIFT: u32 = 24; // where a port event's port number sits
const CODE_SHIFT: u32 = 24; // where the completion code sits in an event's status
const CODE_SUCCESS: u32 = 1;
const CODE_SHORT_PACKET: u32 = 13;
const LENGTH_MASK: u32 = 0xff_ffff;
const EP0_DOORBELL: u32 = 1; // doorbell target 1: endpoint 0

// ---- Contexts (xHCI 1.2, section 6.2) ------------------------------------
const SLOT_SPEED_SHIFT: u32 = 20;
const SLOT_HUB: u32 = 1 << 26; // this device is a hub
const SLOT_ENTRIES_SHIFT: u32 = 27; // "context entries": the last endpoint in use
const SLOT_PORT_SHIFT: u32 = 16; // the controller port ("root hub port number")
const SLOT_PORTS_SHIFT: u32 = 24; // a hub's number of ports
const SLOT_TT_PORT_SHIFT: u32 = 8; // the TT's hub port (its hub slot is in bits 7:0)
const SLOT_THINK_SHIFT: u32 = 16; // a high-speed hub's TT think time
const EP_ERRORS: u32 = 3 << 1; // retry a failing transfer 3 times
const EP_TYPE_SHIFT: u32 = 3;
const EP_TYPE_CONTROL: u32 = 4;
const EP_TYPE_INTERRUPT_IN: u32 = 7;
const EP_BURST_SHIFT: u32 = 8;
const EP_PACKET_SHIFT: u32 = 16;
const EP_INTERVAL_SHIFT: u32 = 16;
const EP_PAYLOAD_SHIFT: u32 = 16;
const DEQUEUE_CYCLE: u64 = 1; // the ring starts with cycle bit 1
const ADD_SLOT: u32 = 1 << 0; // input control context: "add" flags
const ADD_EP0: u32 = 1 << 1;

const RING_TRBS: usize = 16; // TRBs per command or transfer ring (the last is the link)
const EVENT_TRBS: usize = 64;
const MAX_SCRATCHPADS: usize = 64; // pages the controller may ask for, for its own use (the Pi's VL805: 31)
const PAGE: usize = 4096;
const MAX_CONTEXTS: usize = 33; // input control + slot + 31 endpoints
const BIG_CONTEXT: usize = 64; // bytes per context, the larger of the two sizes
const TIMEOUT_MS: u64 = 1000;
const POWER_ON_MS: u64 = 100; // after switching a port on: time to connect (USB 2.0, 7.1.7.3)

/// One TRB, as it sits in memory.
#[repr(C)]
struct Trb {
    parameter: u64,
    status: u32,
    control: u32,
}
const TRB_SIZE: u64 = size_of::<Trb>() as u64;
const TRB_STATUS_AT: u64 = offset_of!(Trb, status) as u64;
const TRB_CONTROL_AT: u64 = offset_of!(Trb, control) as u64;

// ---- Memory shared with the controller (linker.ld's .dma pages, uncached) ----
// The controller wants most of it 64-byte aligned, and scratchpads page aligned.
#[repr(C, align(64))]
struct Align64<T>(T);
#[repr(C, align(4096))]
struct Pages<T>(T);

#[repr(C)]
struct Shared {
    context_pointers: Align64<[u64; MAX_SLOTS + 1]>,
    command_ring: Align64<[Trb; RING_TRBS]>,
    event_ring: Align64<[Trb; EVENT_TRBS]>,
    event_segment: Align64<[u64; 2]>, // the ring's address; its size
    scratchpad_pointers: Align64<[u64; MAX_SCRATCHPADS]>,
}

/// One slot's memory: its rings, buffers and contexts. By slot ID; 0 unused.
#[repr(C, align(64))]
struct SlotMemory {
    ep0_ring: [Trb; RING_TRBS],
    interrupt_rings: [[Trb; RING_TRBS]; CHANNELS],
    buffer: [u8; BUFFER_SIZE],
    reports: [[u8; REPORT_SIZE]; CHANNELS],
    input: [u8; MAX_CONTEXTS * BIG_CONTEXT],
    output: [u8; (MAX_CONTEXTS - 1) * BIG_CONTEXT],
}

// Zero-initialised as far as Rust knows, but .dma isn't cleared at boot
// (linker.ld): we clear what we use before the controller sees it.
#[unsafe(link_section = ".dma")]
static SHARED: Global<Pages<Shared>> = Global::new(unsafe { core::mem::zeroed() });
#[unsafe(link_section = ".dma")]
static SCRATCHPADS: Global<Pages<[[u8; PAGE]; MAX_SCRATCHPADS]>> =
    Global::new(unsafe { core::mem::zeroed() });
#[unsafe(link_section = ".dma")]
static SLOT_MEMORY: Global<Pages<[SlotMemory; MAX_SLOTS + 1]>> =
    Global::new(unsafe { core::mem::zeroed() });

/// The address of a part of SHARED (`offset_of!(Shared, ...)`).
fn shared(offset: usize) -> u64 {
    SHARED.as_ptr() as u64 + offset as u64
}

/// The address of a part of a slot's memory (`offset_of!(SlotMemory, ...)`).
fn slot_memory(slot: usize, offset: usize) -> u64 {
    SLOT_MEMORY.as_ptr() as u64 + (slot.min(MAX_SLOTS) * size_of::<SlotMemory>() + offset) as u64
}

// Volatile reads and writes of that memory. Only ever used with addresses
// inside SHARED and SLOT_MEMORY, worked out by the two functions above.
fn put32(address: u64, value: u32) {
    // SAFETY: see above: our own .dma memory, mapped and aligned.
    unsafe { core::ptr::write_volatile(address as *mut u32, value) }
}

fn put64(address: u64, value: u64) {
    // SAFETY: as for put32.
    unsafe { core::ptr::write_volatile(address as *mut u64, value) }
}

fn get32(address: u64) -> u32 {
    // SAFETY: as for put32.
    unsafe { core::ptr::read_volatile(address as *const u32) }
}

fn zero(address: u64, bytes: usize) {
    // SAFETY: as for put32. (Not volatile, but dma_barrier comes before the
    // controller is told to look.)
    unsafe { core::ptr::write_bytes(address as *mut u8, 0, bytes) }
}

/// Make our writes to shared memory visible to the controller before we tell
/// it to look (a doorbell), and its writes visible to us in order. The whole
/// system ("sy"), since the controller isn't one of the cores.
fn dma_barrier() {
    // SAFETY: a barrier only waits; it changes no state.
    unsafe { core::arch::asm!("dsb sy", options(nostack, preserves_flags)) }
}

/// 64-bit registers are written as two halves, low first.
fn write64(registers: Registers, offset: u64, value: u64) {
    registers.write32(offset, value as u32);
    registers.write32(offset + 4, (value >> 32) as u32);
}

/// Wait until (register & mask) == value; false if that takes too long.
fn wait_register(registers: Registers, offset: u64, mask: u32, value: u32) -> bool {
    let end = ms_from_now(TIMEOUT_MS);
    while registers.read32(offset) & mask != value {
        if passed(end) {
            return false;
        }
    }
    true
}

// ---- Rings -----------------------------------------------------------------
#[derive(Clone, Copy)]
struct Ring {
    trbs: u64,  // where its TRBs are, in .dma memory
    next: u64,  // where the next TRB goes
    cycle: u32, // our current cycle bit
}

impl Ring {
    const NONE: Ring = Ring { trbs: 0, next: 0, cycle: 0 };

    /// An empty ring in the RING_TRBS TRBs at `trbs`; the last one links back.
    fn new(trbs: u64) -> Ring {
        zero(trbs, RING_TRBS * size_of::<Trb>());
        let link = trbs + (RING_TRBS as u64 - 1) * TRB_SIZE;
        put64(link, trbs);
        put32(link + TRB_CONTROL_AT, TRB_LINK << TRB_TYPE_SHIFT | TRB_TOGGLE_CYCLE);
        Ring { trbs, next: 0, cycle: 1 }
    }

    /// Where the next TRB goes, with our cycle bit: what "dequeue" means.
    fn position(&self) -> u64 {
        self.trbs + self.next * TRB_SIZE | self.cycle as u64
    }

    /// Add a TRB, and return its address. The control word, with the cycle
    /// bit, is written last: from that moment the controller may take it.
    fn push(&mut self, parameter: u64, status: u32, control: u32) -> u64 {
        let trb = self.trbs + self.next * TRB_SIZE;
        put64(trb, parameter);
        put32(trb + TRB_STATUS_AT, status);
        dma_barrier();
        put32(trb + TRB_CONTROL_AT, control | self.cycle);
        self.next += 1;
        if self.next == RING_TRBS as u64 - 1 {
            // At the link TRB: hand it over too, then start again with the cycle flipped.
            let link = self.trbs + self.next * TRB_SIZE + TRB_CONTROL_AT;
            put32(link, (get32(link) & !TRB_CYCLE) | self.cycle);
            self.next = 0;
            self.cycle ^= 1;
        }
        trb
    }
}

// ---- Our own notes (ordinary memory) -----------------------------------------

/// A device's interrupt endpoint, one per HID interface we use: its ring,
/// "device context index" (0: not set up) and report size.
#[derive(Clone, Copy)]
struct Channel {
    ring: Ring,
    index: u32,
    report_length: u32,
}

#[derive(Clone, Copy)]
struct Slot {
    ep0: Ring,
    channels: [Channel; CHANNELS],
    last_endpoint: u32, // the highest context index in use
    place: Place,       // where its device is
    hub_ports: u32,     // hubs only
    think_time: u32,
}

/// What a command or control transfer finished with: completion code, slot.
type Done = Option<(u32, usize)>;

struct Xhci {
    running: bool, // started, and not failed
    capability: Registers,
    operational: Registers,
    runtime: Registers,
    doorbells: Registers,
    context_size: u64, // 32 or 64 bytes
    slot_count: usize,
    command_ring: Ring,
    slots: [Slot; MAX_SLOTS + 1],
    event_next: u64,
    event_cycle: u32,
    command_waiting: u64, // the command TRB we wait for
    command_done: Done,
    control_done: Done,
    events: u32, // events handled so far (kernel/idle.rs reports them)
}

const NO_REGISTERS: Registers = unsafe { Registers::new(0) }; // SAFETY: never used before init
const EMPTY_SLOT: Slot = Slot {
    ep0: Ring::NONE,
    channels: [Channel { ring: Ring::NONE, index: 0, report_length: 0 }; CHANNELS],
    last_endpoint: 0,
    place: Place::on_port(0),
    hub_ports: 0,
    think_time: 0,
};
static XHCI: Global<Xhci> = Global::new(Xhci {
    running: false,
    capability: NO_REGISTERS,
    operational: NO_REGISTERS,
    runtime: NO_REGISTERS,
    doorbells: NO_REGISTERS,
    context_size: 0,
    slot_count: 0,
    command_ring: Ring::NONE,
    slots: [EMPTY_SLOT; MAX_SLOTS + 1],
    event_next: 0,
    event_cycle: 0, // init sets it to 1 (all zeros keep XHCI out of the image: .bss)
    command_waiting: 0,
    command_done: None,
    control_done: None,
    events: 0,
});

impl Xhci {
    fn doorbell(&self, slot: usize, target: u32) {
        dma_barrier();
        self.doorbells.write32(slot as u64 * 4, target);
    }

    /// Context `index` of the slot's input context (0 is the input control
    /// context, 1 the slot context, 2 endpoint 0, ...).
    fn context(&self, slot: usize, index: u32) -> u64 {
        slot_memory(slot, offset_of!(SlotMemory, input)) + index as u64 * self.context_size
    }

    /// Fill in the input context's slot context: where the device is, whether
    /// it's a hub, and the last endpoint it uses.
    fn fill_slot_context(&self, slot: usize) {
        let s = &self.slots[slot];
        let place = s.place;
        let context = self.context(slot, 1);
        let hub = if s.hub_ports != 0 { SLOT_HUB } else { 0 };
        put32(context, place.route | place.speed << SLOT_SPEED_SHIFT | hub
            | s.last_endpoint << SLOT_ENTRIES_SHIFT);
        put32(context + 4, place.port << SLOT_PORT_SHIFT | s.hub_ports << SLOT_PORTS_SHIFT);
        put32(context + 8, place.tt_slot | place.tt_port << SLOT_TT_PORT_SHIFT
            | s.think_time << SLOT_THINK_SHIFT);
    }

    /// The next event the controller wrote, if there is one: (parameter,
    /// status, control). Tells the controller we've read it.
    fn next_event(&mut self) -> Option<(u64, u32, u32)> {
        if !self.running {
            return None;
        }
        let trb = shared(offset_of!(Shared, event_ring)) + self.event_next * TRB_SIZE;
        let control = get32(trb + TRB_CONTROL_AT);
        if control & TRB_CYCLE != self.event_cycle {
            return None; // not written by the controller yet: nothing new
        }
        dma_barrier();
        // SAFETY: as for put32 (a 64-bit read of the TRB's parameter).
        let parameter = unsafe { core::ptr::read_volatile(trb as *const u64) };
        let event = (parameter, get32(trb + TRB_STATUS_AT), control);
        self.event_next += 1;
        if self.event_next == EVENT_TRBS as u64 {
            self.event_next = 0;
            self.event_cycle ^= 1;
        }
        // Tell the controller how far we've read, so it can reuse the space.
        let next = shared(offset_of!(Shared, event_ring)) + self.event_next * TRB_SIZE;
        write64(self.runtime, RT_ERDP, next | ERDP_BUSY);
        self.events = self.events.wrapping_add(1);
        Some(event)
    }
}

/// The value of an endpoint context's second word for endpoint 0.
fn ep0_info(max_packet: u32) -> u32 {
    EP_ERRORS | EP_TYPE_CONTROL << EP_TYPE_SHIFT | max_packet << EP_PACKET_SHIFT
}

// ---- Events ------------------------------------------------------------------
fn handle_event((parameter, status, control): (u64, u32, u32)) {
    let kind = (control >> TRB_TYPE_SHIFT) & TRB_TYPE_MASK;
    let mut code = status >> CODE_SHIFT;
    let slot = (control >> SLOT_SHIFT) as usize;

    if kind == TRB_COMMAND_EVENT {
        XHCI.with(|x| {
            if parameter == x.command_waiting {
                x.command_done = Some((code, slot));
            }
        });
    } else if kind == TRB_TRANSFER_EVENT && slot > 0 && slot <= XHCI.with(|x| x.slot_count) {
        let endpoint = (control >> ENDPOINT_SHIFT) & ENDPOINT_MASK;
        if endpoint == 1 {
            XHCI.with(|x| x.control_done = Some((code, slot))); // endpoint 0, the control endpoint
        }
        for channel in 0..CHANNELS {
            let c = XHCI.with(|x| x.slots[slot].channels[channel]);
            if endpoint != c.index {
                continue;
            }
            if cfg!(kernel_test = "lostreport") {
                static REPORTS: Global<u32> = Global::new(0);
                REPORTS.set(REPORTS.get() + 1);
                if REPORTS.get() == 3 {
                    code = 4; // test build (TST-26): pretend the third report failed
                }
            }
            let residue = status & LENGTH_MASK;
            // Not from inside XHCI.with: usb.rs calls us back (request_report).
            usb::report_received(slot, channel, match code {
                CODE_SUCCESS | CODE_SHORT_PACKET => Ok(c.report_length.saturating_sub(residue) as usize),
                _ => Err(code),
            });
        }
    } else if kind == TRB_PORT_EVENT {
        usb::port_changed(parameter as u32 >> PORT_ID_SHIFT);
    }
}

/// Handle everything the controller has reported since the last call.
pub fn poll() {
    while let Some(event) = XHCI.with(|x| x.next_event()) {
        handle_event(event);
    }
}

/// How many events the controller has sent so far (IDLE_DEBUG, kernel/idle.rs).
pub fn events() -> u32 {
    XHCI.with(|x| x.events)
}

/// Poll until `result` (where handle_event notes a completion) has something,
/// or time out.
fn wait_for(result: fn(&Xhci) -> Done) -> Done {
    let end = ms_from_now(TIMEOUT_MS);
    loop {
        if let done @ Some(_) = XHCI.with(|x| result(x)) {
            return done;
        }
        poll();
        if passed(end) {
            return None;
        }
    }
}

/// Send a command (about this slot's endpoint, if it's about one), wait for
/// its completion event, and return the slot it names.
fn endpoint_command(parameter: u64, kind: u32, slot: usize, endpoint: u32) -> Result<usize, ()> {
    XHCI.with(|x| {
        x.command_done = None;
        x.command_waiting = x.command_ring.push(parameter, 0, kind << TRB_TYPE_SHIFT
            | (slot as u32) << SLOT_SHIFT | endpoint << ENDPOINT_SHIFT);
        x.doorbell(0, 0); // doorbell 0 is the command ring's
    });
    match wait_for(|x| x.command_done) {
        Some((CODE_SUCCESS, slot)) => Ok(slot),
        _ => Err(()),
    }
}

fn command(parameter: u64, kind: u32, slot: usize) -> Result<usize, ()> {
    endpoint_command(parameter, kind, slot, 0)
}

// ---- Starting the controller ------------------------------------------------

/// UEFI firmware uses the controller for its own keyboard. Ask for it politely
/// (USB-7): set "OS owned" and wait for the firmware to let go.
fn take_from_firmware(capability: Registers) {
    let mut offset = (capability.read32(CAP_HCCPARAMS1) >> 16) as u64 * 4;
    while offset != 0 {
        let value = capability.read32(offset);
        if value & CAP_ID_MASK == CAP_ID_LEGACY && value & LEGACY_BIOS_OWNED != 0 {
            capability.write8(offset + LEGACY_OS_OWNED_BYTE, 1);
            if !wait_register(capability, offset, LEGACY_BIOS_OWNED, 0) {
                kprint!("usb: the firmware didn't let go of the controller; taking it anyway\n");
            }
        }
        let next = (value >> 8) & 0xff; // in 4-byte units; 0 = the last one
        offset = if next != 0 { offset + next as u64 * 4 } else { 0 };
    }
}

/// Take the controller from the firmware, reset it, and start it. Returns the
/// number of ports, or None (after printing why).
pub fn init(registers: u64) -> Option<u32> {
    // SAFETY: `registers` is BAR0 of an xHCI controller (drivers/pci.rs), which
    // usb::find_controller had mapped as device memory; the other blocks are
    // where its capability registers say.
    let (capability, operational, runtime, doorbells) = unsafe {
        let capability = Registers::new(registers);
        (capability,
         Registers::new(registers + (capability.read32(CAP_LENGTH) & 0xff) as u64),
         Registers::new(registers + (capability.read32(CAP_RTSOFF) & !RTSOFF_MASK) as u64),
         Registers::new(registers + (capability.read32(CAP_DBOFF) & !DBOFF_MASK) as u64))
    };
    let params1 = capability.read32(CAP_HCSPARAMS1);
    let params2 = capability.read32(CAP_HCSPARAMS2);
    let port_count = params1 >> 24;
    let slot_count = ((params1 & 0xff) as usize).min(MAX_SLOTS);
    let context_size = if capability.read32(CAP_HCCPARAMS1) & CONTEXT_64_BYTES != 0 { 64 } else { 32 };
    let scratchpad_count = (((params2 >> 21) & 0x1f) << 5 | ((params2 >> 27) & 0x1f)) as usize;

    take_from_firmware(capability);

    // Stop it, then reset it: a clean start, whatever the firmware did.
    operational.write32(OP_USBCMD, operational.read32(OP_USBCMD) & !USBCMD_RUN);
    let mut ok = wait_register(operational, OP_USBSTS, USBSTS_HALTED, USBSTS_HALTED);
    operational.write32(OP_USBCMD, USBCMD_RESET);
    ok &= wait_register(operational, OP_USBCMD, USBCMD_RESET, 0);
    ok &= wait_register(operational, OP_USBSTS, USBSTS_NOT_READY, 0);
    if !ok {
        kprint!("usb: the controller didn't reset\n");
        return None;
    }
    if scratchpad_count > MAX_SCRATCHPADS {
        kprint!("usb: the controller wants {} scratchpad pages, we have {}\n", scratchpad_count,
                MAX_SCRATCHPADS);
        return None;
    }

    // Its memory: device contexts (and scratchpads in entry 0), the command
    // ring, the event ring with its one-entry segment table.
    zero(shared(0), size_of::<Shared>());
    let pointers = shared(offset_of!(Shared, scratchpad_pointers));
    for i in 0..scratchpad_count {
        put64(pointers + i as u64 * 8, SCRATCHPADS.as_ptr() as u64 + (i * PAGE) as u64);
    }
    let context_pointers = shared(offset_of!(Shared, context_pointers));
    put64(context_pointers, if scratchpad_count != 0 { pointers } else { 0 });
    let command_ring = shared(offset_of!(Shared, command_ring));
    let event_ring = shared(offset_of!(Shared, event_ring));
    let event_segment = shared(offset_of!(Shared, event_segment));
    put64(event_segment, event_ring);
    put64(event_segment + 8, EVENT_TRBS as u64);
    XHCI.with(|x| {
        *x = Xhci { capability, operational, runtime, doorbells, context_size, slot_count,
                    command_ring: Ring::new(command_ring), event_next: 0, event_cycle: 1, ..*x };
    });

    operational.write32(OP_CONFIG, slot_count as u32);
    write64(operational, OP_DCBAAP, context_pointers);
    write64(operational, OP_CRCR, command_ring | DEQUEUE_CYCLE);
    runtime.write32(RT_ERSTSZ, 1);
    write64(runtime, RT_ERDP, event_ring);
    write64(runtime, RT_ERSTBA, event_segment); // the high half starts it
    dma_barrier();
    operational.write32(OP_USBCMD, USBCMD_RUN);
    if !wait_register(operational, OP_USBSTS, USBSTS_HALTED, 0) {
        kprint!("usb: the controller didn't start\n");
        return None;
    }
    XHCI.with(|x| x.running = true);

    // Power every port (most controllers already did), and if we switched
    // one on, give its device time to connect before usb.rs looks.
    let mut switched_on = false;
    for port in 1..=port_count {
        let portsc = port_register(port);
        if operational.read32(portsc) & PORT_POWER == 0 {
            operational.write32(portsc, (operational.read32(portsc) & PORT_PRESERVE) | PORT_POWER);
            switched_on = true;
        }
    }
    if switched_on {
        pause_ms(POWER_ON_MS);
    }
    Some(port_count)
}

// ---- Ports --------------------------------------------------------------------

/// Where port `port`'s status and control register is, in the operational ones.
fn port_register(port: u32) -> u64 {
    OP_PORTSC + (port as u64 - 1) * PORT_STRIDE
}

fn portsc(port: u32) -> u32 {
    XHCI.with(|x| x.operational).read32(port_register(port))
}

/// Is something connected to the port?
pub fn port_connected(port: u32) -> bool {
    portsc(port) & PORT_CONNECTED != 0
}

/// The speed of the device on the port (SPEED_...).
pub fn port_speed(port: u32) -> u32 {
    (portsc(port) >> PORT_SPEED_SHIFT) & PORT_SPEED_MASK
}

/// Clear the port's "something changed" flags, so the controller reports the
/// next change. True if one of them was "a device was connected or disconnected".
pub fn port_clear_changes(port: u32) -> bool {
    let value = portsc(port);
    XHCI.with(|x| x.operational)
        .write32(port_register(port), (value & PORT_PRESERVE) | (value & PORT_CHANGES));
    value & PORT_CONNECT_CHANGE != 0
}

/// Reset the port and wait until it's enabled. Always reset, even a port
/// that's already enabled (USB 3 ports enable themselves): the reset also
/// resets the device, which may remember things from before, such as a
/// previous run of Heniek before a reboot.
pub fn port_reset(port: u32) -> Result<(), ()> {
    let operational = XHCI.with(|x| x.operational);
    let register = port_register(port);
    operational.write32(register, (operational.read32(register) & PORT_PRESERVE) | PORT_RESET);
    if !wait_register(operational, register, PORT_RESET_CHANGE, PORT_RESET_CHANGE) {
        return Err(());
    }
    port_clear_changes(port);
    if portsc(port) & PORT_ENABLED != 0 { Ok(()) } else { Err(()) }
}

// ---- Slots and endpoints --------------------------------------------------------

/// Get a slot for a new device: its slot ID.
pub fn enable_slot() -> Option<usize> {
    let slot = command(0, TRB_ENABLE_SLOT, 0).ok()?;
    XHCI.with(|x| {
        if slot < 1 || slot > x.slot_count {
            return None;
        }
        x.slots[slot].channels.iter_mut().for_each(|c| c.index = 0);
        x.slots[slot].last_endpoint = 1;
        x.slots[slot].hub_ports = 0;
        Some(slot)
    })
}

/// Give a slot back.
pub fn disable_slot(slot: usize) {
    let _ = command(0, TRB_DISABLE_SLOT, slot);
    put64(shared(offset_of!(Shared, context_pointers)) + slot as u64 * 8, 0);
    XHCI.with(|x| x.slots[slot].channels.iter_mut().for_each(|c| c.index = 0));
}

/// Give the device in `slot` (at `place`) its address, with endpoint 0
/// accepting packets of max_packet bytes.
pub fn address_device(slot: usize, place: &Place, max_packet: u32) -> Result<(), ()> {
    let input = XHCI.with(|x| {
        zero(slot_memory(slot, 0), size_of::<SlotMemory>());
        let ep0_ring = slot_memory(slot, offset_of!(SlotMemory, ep0_ring));
        x.slots[slot].ep0 = Ring::new(ep0_ring);
        x.slots[slot].place = *place;
        put32(x.context(slot, 0) + 4, ADD_SLOT | ADD_EP0); // input control: what to set up
        x.fill_slot_context(slot);
        let ep0 = x.context(slot, 2);
        put32(ep0 + 4, ep0_info(max_packet));
        put64(ep0 + 8, ep0_ring | DEQUEUE_CYCLE);
        put32(ep0 + 16, SETUP_PACKET_SIZE); // "average TRB length"
        put64(shared(offset_of!(Shared, context_pointers)) + slot as u64 * 8,
              slot_memory(slot, offset_of!(SlotMemory, output)));
        slot_memory(slot, offset_of!(SlotMemory, input))
    });
    command(input, TRB_ADDRESS_DEVICE, slot).map(drop)
}

/// Change endpoint 0's packet size, once the device has told us its real one.
pub fn set_max_packet(slot: usize, max_packet: u32) -> Result<(), ()> {
    let input = XHCI.with(|x| {
        put32(x.context(slot, 0) + 4, ADD_EP0);
        put32(x.context(slot, 2) + 4, ep0_info(max_packet));
        slot_memory(slot, offset_of!(SlotMemory, input))
    });
    command(input, TRB_EVALUATE, slot).map(drop)
}

/// The device in `slot` is a hub with `ports` ports (and, if high speed, a TT
/// that needs `think_time`, 0-3). The controller learns it together with the
/// hub's status endpoint (configure_interrupt_in), so call this first.
pub fn set_hub(slot: usize, ports: u32, think_time: u32) {
    XHCI.with(|x| {
        x.slots[slot].hub_ports = ports;
        x.slots[slot].think_time = think_time;
    });
}

/// The slot's buffer, where control transfers put what the device sent.
/// Take it afresh after every transfer, and don't keep it: the controller
/// writes it during the next one.
pub fn buffer(slot: usize) -> &'static mut [u8; BUFFER_SIZE] {
    // SAFETY: the slot's own buffer in SLOT_MEMORY. The controller only writes
    // it while `control` waits, never while the caller looks at it.
    unsafe { &mut *(slot_memory(slot, offset_of!(SlotMemory, buffer)) as *mut [u8; BUFFER_SIZE]) }
}

/// The report a channel's interrupt endpoint delivered last (the same rules
/// as for `buffer`: valid until the next request_report).
pub fn report(slot: usize, channel: usize) -> &'static [u8; REPORT_SIZE] {
    let report = slot_memory(slot, offset_of!(SlotMemory, reports) + channel * REPORT_SIZE);
    // SAFETY: the channel's own report buffer; no transfer into it is running
    // between its completion event and the next request_report.
    unsafe { &*(report as *const [u8; REPORT_SIZE]) }
}

/// A control transfer on endpoint 0: a USB request, with up to `length` bytes
/// of data in (request_type bit 7 set) or out, through the slot's buffer.
/// Ok if the device accepted it.
pub fn control(slot: usize, request_type: u8, request: u8, value: u16, index: u16, length: u16)
    -> Result<(), ()> {
    let into_host = request_type & REQUEST_TYPE_IN != 0;
    let transfer = if length == 0 { SETUP_NO_DATA } else if into_host { SETUP_IN } else { SETUP_OUT };
    let setup = request_type as u64 | (request as u64) << 8 | (value as u64) << 16
        | (index as u64) << 32 | (length as u64) << 48;

    // Three stages: setup (the request itself), data (if any), status.
    XHCI.with(|x| {
        let ring = &mut x.slots[slot].ep0;
        ring.push(setup, SETUP_PACKET_SIZE,
                  TRB_SETUP << TRB_TYPE_SHIFT | TRB_IMMEDIATE | transfer << SETUP_TRANSFER_SHIFT);
        if length != 0 {
            ring.push(slot_memory(slot, offset_of!(SlotMemory, buffer)), length as u32,
                      TRB_DATA << TRB_TYPE_SHIFT | if into_host { TRB_DIR_IN } else { 0 });
        }
        let status_in = if length != 0 && into_host { 0 } else { TRB_DIR_IN };
        ring.push(0, 0, TRB_STATUS << TRB_TYPE_SHIFT | TRB_IOC | status_in);
        x.control_done = None;
        x.doorbell(slot, EP0_DOORBELL);
    });
    match wait_for(|x| x.control_done) {
        Some((CODE_SUCCESS | CODE_SHORT_PACKET, _)) => Ok(()),
        _ => Err(()),
    }
}

/// The endpoint context's "interval": 2^interval x 125 microseconds.
fn interval_exponent(speed: u32, interval: u32) -> u32 {
    if speed == SPEED_HIGH || speed == SPEED_SUPER {
        return if (1..=16).contains(&interval) { interval - 1 } else { 0 }; // already 2^(n-1)
    }
    let mut exponent = 3; // full and low speed count in milliseconds: 1 ms = 2^3 x 125 us
    while exponent < 10 && 1 << (exponent + 1) <= interval * 8 {
        exponent += 1;
    }
    exponent
}

/// Set up an interrupt-IN endpoint (number 1-15) as the slot's channel 0 or 1,
/// then ask it for one report at a time (`request_report`): the answer
/// arrives through usb::report_received(). A device can have one per HID
/// interface: Parallels' pointer has an absolute one and a relative one. A hub
/// has one: "these of my ports changed".
pub fn configure_interrupt_in(slot: usize, channel: usize, endpoint: u32, max_packet: u32,
                              interval: u32, max_burst: u32) -> Result<(), ()> {
    let index = endpoint * 2 + 1; // device context index: IN endpoints are the odd ones
    let payload = max_packet * (max_burst + 1);
    let input = XHCI.with(|x| {
        // Add this endpoint; endpoints added before stay as they are.
        let input = slot_memory(slot, offset_of!(SlotMemory, input));
        zero(input, MAX_CONTEXTS * BIG_CONTEXT);
        let trbs = slot_memory(slot, offset_of!(SlotMemory, interrupt_rings)
            + channel * RING_TRBS * size_of::<Trb>());
        let s = &mut x.slots[slot];
        s.channels[channel].ring = Ring::new(trbs);
        s.last_endpoint = s.last_endpoint.max(index);
        let speed = s.place.speed;
        put32(x.context(slot, 0) + 4, ADD_SLOT | 1 << index);
        x.fill_slot_context(slot);
        let ep = x.context(slot, index + 1);
        put32(ep, interval_exponent(speed, interval) << EP_INTERVAL_SHIFT);
        put32(ep + 4, EP_ERRORS | EP_TYPE_INTERRUPT_IN << EP_TYPE_SHIFT
            | max_burst << EP_BURST_SHIFT | max_packet << EP_PACKET_SHIFT);
        put64(ep + 8, trbs | DEQUEUE_CYCLE);
        put32(ep + 16, max_packet | payload << EP_PAYLOAD_SHIFT);
        input
    });
    command(input, TRB_CONFIGURE_EP, slot)?;
    XHCI.with(|x| x.slots[slot].channels[channel].index = index);
    Ok(())
}

/// Ask a channel's endpoint for its next report, of up to `length` bytes.
pub fn request_report(slot: usize, channel: usize, length: u32) {
    let report = slot_memory(slot, offset_of!(SlotMemory, reports) + channel * REPORT_SIZE);
    XHCI.with(|x| {
        let c = &mut x.slots[slot].channels[channel];
        c.report_length = length;
        c.ring.push(report, length, TRB_NORMAL << TRB_TYPE_SHIFT | TRB_IOC | TRB_SHORT_OK);
        let index = c.index;
        x.doorbell(slot, index);
    });
}

/// After a failed report, the endpoint is "halted" (or, if we only gave up on
/// it, still "running"). Either way: stop it, point it at the next free TRB
/// of its ring, and it's ready for request_report() again.
pub fn restart_interrupt(slot: usize, channel: usize) -> Result<(), ()> {
    let c = XHCI.with(|x| x.slots[slot].channels[channel]);
    if c.index == 0 {
        return Err(());
    }
    // Only one of these two applies, depending on the endpoint's state: the
    // other one fails, which is fine.
    let _ = endpoint_command(0, TRB_RESET_ENDPOINT, slot, c.index);
    let _ = endpoint_command(0, TRB_STOP_ENDPOINT, slot, c.index);
    endpoint_command(c.ring.position(), TRB_SET_DEQUEUE, slot, c.index).map(drop)
}
