/*
 * xhci.c — the USB 3 controller: registers, rings and contexts (PRD 0010 USB-1)
 *
 * An xHCI controller ("eXtensible Host Controller Interface", every USB 3
 * controller since about 2010) does the actual USB traffic by itself. We
 * talk to it mostly through memory, not registers:
 *
 *   command ring   we write commands ("give me a slot", "address this
 *                  device") as 16-byte TRBs ("transfer request blocks"),
 *                  then ring a doorbell register
 *   transfer rings one per endpoint: what to send to or ask from a device
 *   event ring     the controller writes back what happened: "command done",
 *                  "transfer done", "something changed on port 3"
 *   contexts       the controller's notes about each device and endpoint,
 *                  in memory we give it (the "device context base array")
 *
 * A ring is an array of TRBs used round and round. Who owns a TRB is told
 * by its "cycle" bit: the producer writes TRBs with its current cycle value,
 * and flips that value every time it wraps around. So the consumer knows a
 * TRB is new when its cycle bit matches what it expects. The last TRB of our
 * rings is a "link" TRB pointing back to the start.
 *
 *   command ring:  [cmd][cmd][   ][   ] ... [link -> start]
 *                    ^ written, cycle=1      ^ we flip our cycle here
 *
 * All this memory is in the kernel's .dma pages (linker.ld), mapped uncached
 * (cpu/mmu.c), so the controller and the CPU always see the same bytes.
 * Heniek doesn't use interrupts: xhci_poll() reads the event ring whenever
 * the kernel waits for input. Every wait has a timeout (USB-1).
 *
 * Read next: drivers/usb.c, which uses this to talk to devices.
 * Reference: eXtensible Host Controller Interface 1.2 (Intel), chapters 4 and 6.
 */
#include <stdint.h>

#include "drivers/xhci.h"
#include "cpu/cpu.h"
#include "kernel/kernel.h"
#include "lib/string.h"

/* ---- Registers (xHCI 1.2, chapter 5) ---------------------------------- */
/* Capability registers, at the start of BAR0. */
#define CAP_LENGTH     0x00 /* byte: where the operational registers start */
#define CAP_HCSPARAMS1 0x04 /* slots (7:0) and ports (31:24) */
#define CAP_HCSPARAMS2 0x08 /* scratchpad buffers needed (31:27 low, 25:21 high) */
#define CAP_HCCPARAMS1 0x10 /* context size (bit 2), extended capabilities (31:16) */
#define CAP_DBOFF      0x14 /* where the doorbells are */
#define CAP_RTSOFF     0x18 /* where the runtime registers are */
/* Operational registers. */
#define OP_USBCMD     0x00
#define OP_USBSTS     0x04
#define OP_CRCR       0x18 /* command ring address */
#define OP_DCBAAP     0x30 /* device context base array address */
#define OP_CONFIG     0x38 /* how many slots we use */
#define OP_PORTSC     0x400 /* port 1's status and control; then every 0x10 bytes */
#define PORT_STRIDE   0x10
#define USBCMD_RUN    (1u << 0)
#define USBCMD_RESET  (1u << 1)
#define USBSTS_HALTED (1u << 0)
#define USBSTS_NOT_READY (1u << 11)
/* Interrupter 0, in the runtime registers: where the event ring is. */
#define RT_ERSTSZ 0x28 /* event ring segment table: how many entries */
#define RT_ERSTBA 0x30 /* ...and its address */
#define RT_ERDP   0x38 /* how far we've read the event ring */
#define ERDP_BUSY (1u << 3) /* "event handler busy": written as 1 to clear it */
/* PORTSC bits. */
#define PORT_CONNECTED (1u << 0)
#define PORT_ENABLED   (1u << 1)
#define PORT_RESET     (1u << 4)
#define PORT_POWER     (1u << 9)
#define PORT_SPEED_SHIFT 10
#define PORT_SPEED_MASK  0xf
#define PORT_CHANGES   0x00fe0000u /* "something changed" bits 17-23: write 1 to clear */
/* The bits to write back as they are: read-only ones, and the ones that keep
 * a setting, port power (bit 9) above all. Leaving power out switches the
 * port off on every write, on controllers that let us switch it (the Pi's
 * VL805; QEMU's and Parallels' keep power on whatever we write). Not in it:
 * "enabled" (writing 1 disables the port), reset, and the change bits. */
#define PORT_PRESERVE  0x4f00ffe9u
#define PORT_CONNECT_CHANGE (1u << 17)
#define PORT_RESET_CHANGE (1u << 21)
/* The "USB legacy support" extended capability (USB-7, xHCI 4.22.1). */
#define CAP_ID_LEGACY   1
#define LEGACY_BIOS_OWNED (1u << 16)
#define LEGACY_OS_OWNED_BYTE 3 /* write 1 to this byte: "the OS wants it" */
#define CONTEXT_64_BYTES (1u << 2)

/* ---- TRBs (xHCI 1.2, section 6.4) --------------------------------------- */
#define TRB_TYPE_SHIFT     10
#define TRB_NORMAL         1
#define TRB_SETUP          2
#define TRB_DATA           3
#define TRB_STATUS         4
#define TRB_LINK           6
#define TRB_ENABLE_SLOT    9
#define TRB_DISABLE_SLOT   10
#define TRB_ADDRESS_DEVICE 11
#define TRB_CONFIGURE_EP   12
#define TRB_EVALUATE       13
#define TRB_RESET_ENDPOINT 14
#define TRB_STOP_ENDPOINT  15
#define TRB_SET_DEQUEUE    16
#define TRB_TRANSFER_EVENT 32
#define TRB_COMMAND_EVENT  33
#define TRB_PORT_EVENT     34
#define TRB_CYCLE          (1u << 0)
#define TRB_TOGGLE_CYCLE   (1u << 1)  /* link TRB: flip the cycle bit here */
#define TRB_SHORT_OK       (1u << 2)  /* "interrupt on short packet" */
#define TRB_IOC            (1u << 5)  /* "interrupt on completion": write an event */
#define TRB_IMMEDIATE      (1u << 6)  /* the data is in the TRB itself (setup packets) */
#define TRB_DIR_IN         (1u << 16)
#define SETUP_NO_DATA      0          /* setup TRB "transfer type" (bits 17:16) */
#define SETUP_OUT          2
#define SETUP_IN           3
#define SETUP_PACKET_SIZE  8
#define SLOT_SHIFT         24         /* where a slot ID sits in a TRB's control word */
#define ENDPOINT_SHIFT     16         /* ...and an endpoint's device context index */
#define CODE_SHIFT         24         /* where the completion code sits in an event's status */
#define CODE_SUCCESS       1
#define CODE_SHORT_PACKET  13
#define LENGTH_MASK        0xffffff

/* ---- Contexts (xHCI 1.2, section 6.2) ------------------------------------ */
#define SLOT_SPEED_SHIFT   20
#define SLOT_HUB           (1u << 26) /* this device is a hub */
#define SLOT_ENTRIES_SHIFT 27 /* "context entries": the last endpoint in use */
#define SLOT_PORT_SHIFT    16 /* the controller port ("root hub port number") */
#define SLOT_PORTS_SHIFT   24 /* a hub's number of ports */
#define SLOT_TT_PORT_SHIFT 8  /* the TT's hub port (its hub slot is in bits 7:0) */
#define SLOT_THINK_SHIFT   16 /* a high-speed hub's TT think time */
#define EP_ERRORS          (3u << 1) /* retry a failing transfer 3 times */
#define EP_TYPE_SHIFT      3
#define EP_TYPE_CONTROL    4
#define EP_TYPE_INTERRUPT_IN 7
#define EP_BURST_SHIFT     8
#define EP_PACKET_SHIFT    16
#define EP_INTERVAL_SHIFT  16
#define EP_PAYLOAD_SHIFT   16
#define DEQUEUE_CYCLE      1  /* the ring starts with cycle bit 1 */
#define ADD_SLOT           (1u << 0) /* input control context: "add" flags */
#define ADD_EP0            (1u << 1)

#define RING_TRBS       16 /* TRBs per command or transfer ring (the last is the link) */
#define EVENT_TRBS      64
#define MAX_SCRATCHPADS 64 /* pages the controller may ask for, for its own use (the Pi's VL805: 31) */
#define PAGE            4096
#define MAX_CONTEXTS    33 /* input control + slot + 31 endpoints */
#define BIG_CONTEXT     64 /* bytes per context, the larger of the two sizes */
#define TIMEOUT_MS      1000
#define POWER_ON_MS     100 /* after switching a port on: time to connect (USB 2.0, 7.1.7.3) */
#define MS_PER_SECOND   1000

struct trb {
    uint32_t parameter_low, parameter_high, status, control;
};

struct ring {
    struct trb *trbs; /* in .dma memory */
    unsigned int next;   /* where the next TRB goes */
    uint32_t cycle;      /* our current cycle bit */
};

/* Memory shared with the controller (linker.ld's .dma pages, uncached). */
#define DMA __attribute__((section(".dma")))
static struct {
    uint64_t context_pointers[XHCI_MAX_SLOTS + 1] __attribute__((aligned(64)));
    struct trb command_ring[RING_TRBS] __attribute__((aligned(64)));
    struct trb event_ring[EVENT_TRBS] __attribute__((aligned(64)));
    struct {
        uint64_t address;
        uint32_t size, reserved;
    } event_segment __attribute__((aligned(64)));
    uint64_t scratchpad_pointers[MAX_SCRATCHPADS] __attribute__((aligned(64)));
} shared DMA __attribute__((aligned(PAGE)));
static uint8_t scratchpads[MAX_SCRATCHPADS][PAGE] DMA __attribute__((aligned(PAGE)));
static struct slot_memory {
    struct trb ep0_ring[RING_TRBS] __attribute__((aligned(64)));
    struct trb interrupt_rings[XHCI_CHANNELS][RING_TRBS] __attribute__((aligned(64)));
    uint8_t buffer[XHCI_BUFFER_SIZE] __attribute__((aligned(64)));
    uint8_t reports[XHCI_CHANNELS][XHCI_REPORT_SIZE] __attribute__((aligned(64)));
    uint8_t input[MAX_CONTEXTS * BIG_CONTEXT] __attribute__((aligned(64)));
    uint8_t output[(MAX_CONTEXTS - 1) * BIG_CONTEXT] __attribute__((aligned(64)));
} slot_memory[XHCI_MAX_SLOTS + 1] DMA __attribute__((aligned(PAGE))); /* by slot ID; 0 unused */

/* Our own notes (ordinary memory). */
static uint64_t base, operational, runtime, doorbells;
static uint32_t context_size; /* 32 or 64 bytes */
static int port_count, slot_count;
/* A device's interrupt endpoints, by channel (one per HID interface we use):
 * their rings, "device context index" (0: not set up) and report sizes. */
static struct ring command_ring, ep0_rings[XHCI_MAX_SLOTS + 1];
static struct ring interrupt_rings[XHCI_MAX_SLOTS + 1][XHCI_CHANNELS];
static int interrupt_endpoint[XHCI_MAX_SLOTS + 1][XHCI_CHANNELS];
static int report_length[XHCI_MAX_SLOTS + 1][XHCI_CHANNELS];
static int last_endpoint[XHCI_MAX_SLOTS + 1]; /* the highest context index in use */
static struct xhci_place places[XHCI_MAX_SLOTS + 1]; /* where each slot's device is */
static int hub_ports[XHCI_MAX_SLOTS + 1], think_times[XHCI_MAX_SLOTS + 1]; /* hubs only */
static unsigned int event_next;
static uint32_t event_cycle = 1;
static volatile struct {
    int done;
    uint32_t code, slot;
} command_result, control_result;
static uint64_t command_waiting; /* the command TRB we wait for */

/* ---- Small helpers ---------------------------------------------------------- */
static uint32_t read32(uint64_t address)
{
    return *(volatile uint32_t *)address;
}

static void write32(uint64_t address, uint32_t value)
{
    *(volatile uint32_t *)address = value;
}

/* 64-bit registers are written as two halves, low first. */
static void write64(uint64_t address, uint64_t value)
{
    write32(address, (uint32_t)value);
    write32(address + 4, (uint32_t)(value >> 32));
}

/* Make our writes to shared memory visible to the controller before we tell
 * it to look (a doorbell), and its writes visible to us in order. */
static void dma_barrier(void)
{
    __asm__ volatile("dsb sy" : : : "memory");
}

static uint64_t deadline(void)
{
    return read_sysreg(cntpct_el0) + read_sysreg(cntfrq_el0) * TIMEOUT_MS / MS_PER_SECOND;
}

static int passed(uint64_t when)
{
    return read_sysreg(cntpct_el0) > when;
}

/* Wait until (register & mask) == value, or time out (returns -1). */
static int wait_register(uint64_t address, uint32_t mask, uint32_t value)
{
    uint64_t end = deadline();
    while ((read32(address) & mask) != value) {
        if (passed(end)) {
            return -1;
        }
    }
    return 0;
}

static uint32_t *context(uint8_t *contexts, int index)
{
    return (uint32_t *)(contexts + index * context_size);
}

/* ---- Rings ----------------------------------------------------------------- */
static void ring_init(struct ring *ring, struct trb *trbs)
{
    memset(trbs, 0, RING_TRBS * sizeof(struct trb));
    ring->trbs = trbs;
    ring->next = 0;
    ring->cycle = 1;
    struct trb *link = &trbs[RING_TRBS - 1]; /* the last TRB points back to the first */
    link->parameter_low = (uint32_t)(uint64_t)trbs;
    link->parameter_high = (uint32_t)((uint64_t)trbs >> 32);
    link->control = (TRB_LINK << TRB_TYPE_SHIFT) | TRB_TOGGLE_CYCLE;
}

/* Add a TRB. The control word, with the cycle bit, is written last: from that
 * moment the controller may take it. */
static struct trb *ring_push(struct ring *ring, uint64_t parameter, uint32_t status,
                             uint32_t control)
{
    struct trb *trb = &ring->trbs[ring->next];
    trb->parameter_low = (uint32_t)parameter;
    trb->parameter_high = (uint32_t)(parameter >> 32);
    trb->status = status;
    dma_barrier();
    trb->control = control | ring->cycle;
    if (++ring->next == RING_TRBS - 1) {
        /* At the link TRB: hand it over too, then start again with the cycle flipped. */
        struct trb *link = &ring->trbs[RING_TRBS - 1];
        link->control = (link->control & ~TRB_CYCLE) | ring->cycle;
        ring->next = 0;
        ring->cycle ^= 1;
    }
    return trb;
}

static void ring_doorbell(int slot, uint32_t target)
{
    dma_barrier();
    write32(doorbells + slot * 4, target);
}

/* ---- Events ------------------------------------------------------------------ */
static void handle_event(const struct trb *event)
{
    uint32_t type = (event->control >> TRB_TYPE_SHIFT) & 0x3f;
    uint32_t code = event->status >> CODE_SHIFT;
    int slot = (int)(event->control >> SLOT_SHIFT);

    if (type == TRB_COMMAND_EVENT) {
        uint64_t trb = event->parameter_low | (uint64_t)event->parameter_high << 32;
        if (trb == command_waiting) {
            command_result.code = code;
            command_result.slot = (uint32_t)slot;
            command_result.done = 1;
        }
    } else if (type == TRB_TRANSFER_EVENT && slot > 0 && slot <= slot_count) {
        int endpoint = (int)(event->control >> 16) & 0x1f;
        if (endpoint == 1) { /* endpoint 0, the control endpoint */
            control_result.code = code;
            control_result.done = 1;
        }
        for (int channel = 0; channel < XHCI_CHANNELS; channel++) {
            if (endpoint != interrupt_endpoint[slot][channel]) {
                continue;
            }
#ifdef KERNEL_TEST_LOSTREPORT
            static int reports;
            if (++reports == 3) {
                code = 4; /* test build (TST-26): pretend the third report failed */
            }
#endif
            int ok = code == CODE_SUCCESS || code == CODE_SHORT_PACKET;
            int residue = (int)(event->status & LENGTH_MASK);
            usb_report_received(slot, channel,
                                ok ? report_length[slot][channel] - residue : -(int)code);
        }
    } else if (type == TRB_PORT_EVENT) {
        usb_port_changed((int)(event->parameter_low >> 24));
    }
}

#ifdef IDLE_DEBUG
uint32_t xhci_events; /* events handled so far */
#endif

void xhci_poll(void)
{
    if (!base) {
        return;
    }
    for (;;) {
        volatile struct trb *next = &shared.event_ring[event_next];
        if ((next->control & TRB_CYCLE) != event_cycle) {
            break; /* not written by the controller yet: nothing new */
        }
        dma_barrier();
        struct trb event = {next->parameter_low, next->parameter_high, next->status,
                            next->control};
        if (++event_next == EVENT_TRBS) {
            event_next = 0;
            event_cycle ^= 1;
        }
        /* Tell the controller how far we've read, so it can reuse the space. */
        write64(runtime + RT_ERDP, (uint64_t)&shared.event_ring[event_next] | ERDP_BUSY);
#ifdef IDLE_DEBUG
        xhci_events++; /* kernel/idle.c reports how many */
#endif
        handle_event(&event);
    }
}

/* Poll until *done is set, or time out (returns -1). */
static int wait_for(volatile int *done)
{
    uint64_t end = deadline();
    while (!*done) {
        xhci_poll();
        if (passed(end)) {
            return -1;
        }
    }
    return 0;
}

/* Send a command (about this slot's endpoint, if it's about one) and wait
 * for its completion event. */
static int endpoint_command(uint64_t parameter, uint32_t type, int slot, int endpoint)
{
    command_result.done = 0;
    command_waiting = (uint64_t)ring_push(&command_ring, parameter, 0,
                                          type << TRB_TYPE_SHIFT | (uint32_t)slot << SLOT_SHIFT |
                                              (uint32_t)endpoint << ENDPOINT_SHIFT);
    ring_doorbell(0, 0); /* doorbell 0 is the command ring's */
    if (wait_for(&command_result.done) != 0 || command_result.code != CODE_SUCCESS) {
        return -1;
    }
    return 0;
}

static int command(uint64_t parameter, uint32_t type, int slot)
{
    return endpoint_command(parameter, type, slot, 0);
}

/* ---- Starting the controller ------------------------------------------------ */

/* UEFI firmware uses the controller for its own keyboard. Ask for it politely
 * (USB-7): set "OS owned" and wait for the firmware to let go. */
static void take_from_firmware(void)
{
    uint32_t offset = (read32(base + CAP_HCCPARAMS1) >> 16) * 4;
    while (offset) {
        uint64_t capability = base + offset;
        uint32_t value = read32(capability);
        if ((value & 0xff) == CAP_ID_LEGACY && (value & LEGACY_BIOS_OWNED)) {
            *(volatile uint8_t *)(capability + LEGACY_OS_OWNED_BYTE) = 1;
            if (wait_register(capability, LEGACY_BIOS_OWNED, 0) != 0) {
                kprintf("usb: the firmware didn't let go of the controller; taking it anyway\n");
            }
        }
        uint32_t next = (value >> 8) & 0xff; /* in 4-byte units; 0 = the last one */
        offset = next ? offset + next * 4 : 0;
    }
}

int xhci_init(uint64_t registers)
{
    base = registers;
    operational = base + (read32(base + CAP_LENGTH) & 0xff);
    runtime = base + (read32(base + CAP_RTSOFF) & ~0x1fu);
    doorbells = base + (read32(base + CAP_DBOFF) & ~0x3u);
    uint32_t params1 = read32(base + CAP_HCSPARAMS1);
    uint32_t params2 = read32(base + CAP_HCSPARAMS2);
    port_count = (int)(params1 >> 24);
    slot_count = (int)(params1 & 0xff) < XHCI_MAX_SLOTS ? (int)(params1 & 0xff) : XHCI_MAX_SLOTS;
    context_size = (read32(base + CAP_HCCPARAMS1) & CONTEXT_64_BYTES) ? 64 : 32;
    uint32_t scratchpad_count = ((params2 >> 21) & 0x1f) << 5 | ((params2 >> 27) & 0x1f);

    take_from_firmware();

    /* Stop it, then reset it: a clean start, whatever the firmware did. */
    write32(operational + OP_USBCMD, read32(operational + OP_USBCMD) & ~USBCMD_RUN);
    int failed = wait_register(operational + OP_USBSTS, USBSTS_HALTED, USBSTS_HALTED);
    write32(operational + OP_USBCMD, USBCMD_RESET);
    failed |= wait_register(operational + OP_USBCMD, USBCMD_RESET, 0);
    failed |= wait_register(operational + OP_USBSTS, USBSTS_NOT_READY, 0);
    if (failed) {
        kprintf("usb: the controller didn't reset\n");
        base = 0;
        return -1;
    }
    if (scratchpad_count > MAX_SCRATCHPADS) {
        kprintf("usb: the controller wants %u scratchpad pages, we have %u\n", scratchpad_count,
                MAX_SCRATCHPADS);
        base = 0;
        return -1;
    }

    /* Its memory: device contexts (and scratchpads in entry 0), the command
     * ring, the event ring with its one-entry segment table. */
    memset(&shared, 0, sizeof(shared));
    for (uint32_t i = 0; i < scratchpad_count; i++) {
        shared.scratchpad_pointers[i] = (uint64_t)scratchpads[i];
    }
    shared.context_pointers[0] = scratchpad_count ? (uint64_t)shared.scratchpad_pointers : 0;
    ring_init(&command_ring, shared.command_ring);
    shared.event_segment.address = (uint64_t)shared.event_ring;
    shared.event_segment.size = EVENT_TRBS;
    event_next = 0;
    event_cycle = 1;

    write32(operational + OP_CONFIG, (uint32_t)slot_count);
    write64(operational + OP_DCBAAP, (uint64_t)shared.context_pointers);
    write64(operational + OP_CRCR, (uint64_t)shared.command_ring | DEQUEUE_CYCLE);
    write32(runtime + RT_ERSTSZ, 1);
    write64(runtime + RT_ERDP, (uint64_t)shared.event_ring);
    write64(runtime + RT_ERSTBA, (uint64_t)&shared.event_segment); /* the high half starts it */
    dma_barrier();
    write32(operational + OP_USBCMD, USBCMD_RUN);
    if (wait_register(operational + OP_USBSTS, USBSTS_HALTED, 0) != 0) {
        kprintf("usb: the controller didn't start\n");
        base = 0;
        return -1;
    }

    /* Power every port (most controllers already did), and if we switched
     * one on, give its device time to connect before usb.c looks. */
    int switched_on = 0;
    for (int port = 1; port <= port_count; port++) {
        uint64_t portsc = operational + OP_PORTSC + (uint64_t)(port - 1) * PORT_STRIDE;
        if (!(read32(portsc) & PORT_POWER)) {
            write32(portsc, (read32(portsc) & PORT_PRESERVE) | PORT_POWER);
            switched_on = 1;
        }
    }
    if (switched_on) {
        uint64_t end = read_sysreg(cntpct_el0) + read_sysreg(cntfrq_el0) * POWER_ON_MS / MS_PER_SECOND;
        while (!passed(end)) {
        }
    }
    return port_count;
}

/* ---- Ports ------------------------------------------------------------------- */
static uint64_t port_register(int port)
{
    return operational + OP_PORTSC + (uint64_t)(port - 1) * PORT_STRIDE;
}

int xhci_port_connected(int port)
{
    return (read32(port_register(port)) & PORT_CONNECTED) != 0;
}

int xhci_port_speed(int port)
{
    return (int)((read32(port_register(port)) >> PORT_SPEED_SHIFT) & PORT_SPEED_MASK);
}

int xhci_port_clear_changes(int port)
{
    uint32_t value = read32(port_register(port));
    write32(port_register(port), (value & PORT_PRESERVE) | (value & PORT_CHANGES));
    return (value & PORT_CONNECT_CHANGE) != 0;
}

/* Always reset, even a port that's already enabled (USB 3 ports enable
 * themselves): the reset also resets the device, which may remember things
 * from before, such as a previous run of Heniek before a reboot. */
int xhci_port_reset(int port)
{
    uint64_t portsc = port_register(port);
    write32(portsc, (read32(portsc) & PORT_PRESERVE) | PORT_RESET);
    if (wait_register(portsc, PORT_RESET_CHANGE, PORT_RESET_CHANGE) != 0) {
        return -1;
    }
    xhci_port_clear_changes(port);
    return (read32(portsc) & PORT_ENABLED) ? 0 : -1;
}

/* ---- Slots and endpoints ----------------------------------------------------- */
int xhci_enable_slot(void)
{
    if (command(0, TRB_ENABLE_SLOT, 0) != 0) {
        return -1;
    }
    int slot = (int)command_result.slot;
    if (slot < 1 || slot > slot_count) {
        return -1;
    }
    memset(interrupt_endpoint[slot], 0, sizeof(interrupt_endpoint[slot]));
    last_endpoint[slot] = 1;
    hub_ports[slot] = 0;
    return slot;
}

void xhci_disable_slot(int slot)
{
    command(0, TRB_DISABLE_SLOT, slot);
    shared.context_pointers[slot] = 0;
    memset(interrupt_endpoint[slot], 0, sizeof(interrupt_endpoint[slot]));
}

/* Fill in the input context's slot context: where the device is, whether
 * it's a hub, and the last endpoint it uses. */
static void fill_slot_context(int slot)
{
    const struct xhci_place *place = &places[slot];
    uint32_t *slot_context = context(slot_memory[slot].input, 1);
    slot_context[0] = place->route | (uint32_t)place->speed << SLOT_SPEED_SHIFT |
                      (hub_ports[slot] ? SLOT_HUB : 0) |
                      (uint32_t)last_endpoint[slot] << SLOT_ENTRIES_SHIFT;
    slot_context[1] = (uint32_t)place->port << SLOT_PORT_SHIFT |
                      (uint32_t)hub_ports[slot] << SLOT_PORTS_SHIFT;
    slot_context[2] = (uint32_t)place->tt_slot | (uint32_t)place->tt_port << SLOT_TT_PORT_SHIFT |
                      (uint32_t)think_times[slot] << SLOT_THINK_SHIFT;
}

static void fill_ep0_context(struct slot_memory *memory, int max_packet)
{
    uint32_t *ep0 = context(memory->input, 2);
    ep0[1] = EP_ERRORS | EP_TYPE_CONTROL << EP_TYPE_SHIFT | (uint32_t)max_packet << EP_PACKET_SHIFT;
    ep0[2] = (uint32_t)(uint64_t)memory->ep0_ring | DEQUEUE_CYCLE;
    ep0[3] = (uint32_t)((uint64_t)memory->ep0_ring >> 32);
    ep0[4] = SETUP_PACKET_SIZE; /* "average TRB length" */
}

int xhci_address_device(int slot, const struct xhci_place *place, int max_packet)
{
    struct slot_memory *memory = &slot_memory[slot];
    memset(memory, 0, sizeof(*memory));
    ring_init(&ep0_rings[slot], memory->ep0_ring);
    places[slot] = *place;
    context(memory->input, 0)[1] = ADD_SLOT | ADD_EP0; /* input control: what to set up */
    fill_slot_context(slot);
    fill_ep0_context(memory, max_packet);
    shared.context_pointers[slot] = (uint64_t)memory->output;
    return command((uint64_t)memory->input, TRB_ADDRESS_DEVICE, slot);
}

int xhci_set_max_packet(int slot, int max_packet)
{
    struct slot_memory *memory = &slot_memory[slot];
    context(memory->input, 0)[1] = ADD_EP0;
    context(memory->input, 2)[1] = EP_ERRORS | EP_TYPE_CONTROL << EP_TYPE_SHIFT |
                                   (uint32_t)max_packet << EP_PACKET_SHIFT;
    return command((uint64_t)memory->input, TRB_EVALUATE, slot);
}

void xhci_set_hub(int slot, int ports, int think_time)
{
    hub_ports[slot] = ports;
    think_times[slot] = think_time;
}

uint8_t *xhci_buffer(int slot)
{
    return slot_memory[slot].buffer;
}

uint8_t *xhci_report(int slot, int channel)
{
    return slot_memory[slot].reports[channel];
}

int xhci_control(int slot, uint8_t request_type, uint8_t request, uint16_t value,
                 uint16_t index, uint16_t length)
{
    struct ring *ring = &ep0_rings[slot];
    int in = (request_type & 0x80) != 0;
    uint32_t transfer = length == 0 ? SETUP_NO_DATA : (in ? SETUP_IN : SETUP_OUT);
    uint64_t setup = request_type | (uint32_t)request << 8 | (uint32_t)value << 16 |
                     (uint64_t)index << 32 | (uint64_t)length << 48;

    /* Three stages: setup (the request itself), data (if any), status. */
    ring_push(ring, setup, SETUP_PACKET_SIZE,
              TRB_SETUP << TRB_TYPE_SHIFT | TRB_IMMEDIATE | transfer << 16);
    if (length) {
        ring_push(ring, (uint64_t)slot_memory[slot].buffer, length,
                  TRB_DATA << TRB_TYPE_SHIFT | (in ? TRB_DIR_IN : 0));
    }
    ring_push(ring, 0, 0,
              TRB_STATUS << TRB_TYPE_SHIFT | TRB_IOC | ((length && in) ? 0 : TRB_DIR_IN));
    control_result.done = 0;
    ring_doorbell(slot, 1); /* target 1: endpoint 0 */
    if (wait_for(&control_result.done) != 0) {
        return -1;
    }
    return (control_result.code == CODE_SUCCESS || control_result.code == CODE_SHORT_PACKET) ? 0
                                                                                           : -1;
}

/* The endpoint context's "interval": 2^interval x 125 microseconds. */
static uint32_t interval_exponent(int speed, int interval)
{
    if (speed == SPEED_HIGH || speed == SPEED_SUPER) {
        return interval >= 1 && interval <= 16 ? (uint32_t)interval - 1 : 0; /* already 2^(n-1) */
    }
    uint32_t exponent = 3; /* full and low speed count in milliseconds: 1 ms = 2^3 x 125 us */
    while (exponent < 10 && (1 << (exponent + 1)) <= interval * 8) {
        exponent++;
    }
    return exponent;
}

int xhci_configure_interrupt_in(int slot, int channel, int endpoint, int max_packet,
                                int interval, int max_burst)
{
    struct slot_memory *memory = &slot_memory[slot];
    struct trb *trbs = memory->interrupt_rings[channel];
    int index = endpoint * 2 + 1; /* device context index: IN endpoints are the odd ones */
    uint32_t payload = (uint32_t)(max_packet * (max_burst + 1));

    /* Add this endpoint; endpoints added before stay as they are. */
    memset(memory->input, 0, sizeof(memory->input));
    ring_init(&interrupt_rings[slot][channel], trbs);
    last_endpoint[slot] = index > last_endpoint[slot] ? index : last_endpoint[slot];
    context(memory->input, 0)[1] = ADD_SLOT | (1u << index);
    fill_slot_context(slot);
    uint32_t *ep = context(memory->input, index + 1);
    ep[0] = interval_exponent(places[slot].speed, interval) << EP_INTERVAL_SHIFT;
    ep[1] = EP_ERRORS | EP_TYPE_INTERRUPT_IN << EP_TYPE_SHIFT |
            (uint32_t)max_burst << EP_BURST_SHIFT | (uint32_t)max_packet << EP_PACKET_SHIFT;
    ep[2] = (uint32_t)(uint64_t)trbs | DEQUEUE_CYCLE;
    ep[3] = (uint32_t)((uint64_t)trbs >> 32);
    ep[4] = (uint32_t)max_packet | payload << EP_PAYLOAD_SHIFT;
    if (command((uint64_t)memory->input, TRB_CONFIGURE_EP, slot) != 0) {
        return -1;
    }
    interrupt_endpoint[slot][channel] = index;
    return 0;
}

void xhci_request_report(int slot, int channel, int length)
{
    report_length[slot][channel] = length;
    ring_push(&interrupt_rings[slot][channel], (uint64_t)slot_memory[slot].reports[channel],
              (uint32_t)length, TRB_NORMAL << TRB_TYPE_SHIFT | TRB_IOC | TRB_SHORT_OK);
    ring_doorbell(slot, (uint32_t)interrupt_endpoint[slot][channel]);
}

/* After a failed report, the endpoint is "halted" (or, if we only gave up on
 * it, still "running"). Either way: stop it, point it at the next free TRB
 * of its ring, and it's ready for xhci_request_report() again. */
int xhci_restart_interrupt(int slot, int channel)
{
    int index = interrupt_endpoint[slot][channel];
    struct ring *ring = &interrupt_rings[slot][channel];
    if (!index) {
        return -1;
    }
    /* Only one of these two applies, depending on the endpoint's state: the
     * other one fails, which is fine. */
    endpoint_command(0, TRB_RESET_ENDPOINT, slot, index);
    endpoint_command(0, TRB_STOP_ENDPOINT, slot, index);
    return endpoint_command((uint64_t)&ring->trbs[ring->next] | ring->cycle, TRB_SET_DEQUEUE, slot,
                            index);
}
