/*
 * rpi4-pcie.c — switching on the Raspberry Pi 4's PCI Express (PRD 0010 PCI-2, PCI-3)
 *
 * The Pi 4's USB sockets aren't wired to its main chip. They belong to a
 * VL805, a separate USB controller chip, joined to the BCM2711 by one lane
 * of PCI Express. Nobody switches that link on for us, so before USB can
 * work, we do:
 *
 *   1. reset the PCIe controller, and the link (PERST#, PCIe's reset wire)
 *   2. tell the controller how addresses cross the link, both ways:
 *        outbound  the CPU's 0x6_0000_0000.. is PCIe address 0xC000_0000..
 *                  (drivers/pci.c puts the VL805's registers there)
 *        inbound   PCIe addresses 0..4 GiB are RAM addresses 0..4 GiB
 *                  (so the VL805 finds our rings at their real addresses)
 *   3. let go of PERST#, and wait for the link to come up ("train")
 *   4. set up the controller's own bridge to bus 1, where the VL805 is
 *   5. ask the GPU firmware to load the VL805's firmware into it: on newer
 *      Pis that firmware lives in the Pi's boot EEPROM, not in the VL805
 *
 *   CPU ──► PCIe controller (bus 0) ══ one PCIe lane ══► VL805 (bus 1) ──► USB sockets
 *
 * Configuration space isn't ECAM here. One 4 KiB window shows the function
 * an index register picks: board_pcie_config() picks it and returns the
 * window, so drivers/pci.c scans just as it does elsewhere.
 *
 * Broadcom hasn't published this controller's registers. The offsets and the
 * order below come from reading Linux's pcie-brcmstb.c driver and the Pi's
 * device tree, and are written here in our own words (PRD 0010 T2).
 * All of this runs once at boot, before the MMU is on. QEMU's raspi4b has
 * no PCIe controller at all: a probe (cpu/vectors.S) notices that first.
 *
 * Read next: drivers/pci.c, which then finds the VL805 on bus 1.
 * Reference: PCI Express Base Specification, 6.6.1 (100 ms after reset) and
 *            7.5.1.3 (a bridge's bus numbers and windows).
 */
#include <stdint.h>

#include "board/board.h"
#include "cpu/cpu.h"
#include "drivers/mailbox.h"
#include "kernel/kernel.h"

/* The controller's own configuration space (it's a PCI-to-PCI bridge). */
#define RC_COMMAND          0x0004
#define RC_BUS_NUMBERS      0x0018 /* primary, secondary and subordinate bus */
#define RC_IO_WINDOW        0x001c
#define RC_MEMORY_WINDOW    0x0020 /* base and limit, address bits 31:20 */
#define RC_PREFETCH_WINDOW  0x0024
#define RC_LINK_STATUS      0x00be /* in its PCI Express capability */
#define RC_ENDIAN           0x0188 /* bits 3:2; 0 = little endian */
/* The controller's other registers. */
#define MISC_CTRL           0x4008
#define OUT_PCIE_LOW        0x400c /* outbound window: its PCIe address */
#define OUT_PCIE_HIGH       0x4010
#define IN_GISB_WINDOW      0x402c /* inbound windows ("RC_BAR1-3"): size in bits 4:0 */
#define IN_RAM_WINDOW_LOW   0x4034
#define IN_RAM_WINDOW_HIGH  0x4038
#define IN_SCB_WINDOW       0x403c
#define LINK_STATE          0x4068
#define OUT_CPU_BASE_LIMIT  0x4070 /* outbound window: CPU address, in MiB */
#define OUT_CPU_BASE_HIGH   0x4080
#define OUT_CPU_LIMIT_HIGH  0x4084
#define HARD_DEBUG          0x4204
#define CONFIG_DATA         0x8000 /* the window onto the picked function */
#define CONFIG_INDEX        0x9000 /* picks it: bus << 20 | device << 15 | function << 12 */
#define RESETS              0x9210

#define RESET_PERST         (1u << 0)  /* PERST#: 1 = the link (and the VL805) held in reset */
#define RESET_CONTROLLER    (1u << 1)
#define SERDES_POWER_DOWN   (1u << 27) /* the link's transceiver, switched off */
#define MISC_RAM_ACCESS     (1u << 12) /* devices may reach RAM */
#define MISC_MISSING_IS_ONES (1u << 13) /* reading a missing device gives all ones */
#define MISC_BURST_MASK     (3u << 20) /* 0: 128-byte bursts */
#define MISC_RAM_SIZE_SHIFT 27         /* how much RAM the inbound window covers */
#define MISC_RAM_SIZE_MASK  (0x1fu << MISC_RAM_SIZE_SHIFT)
#define WINDOW_SIZE_MASK    0x1f
#define SIZE_4GIB           17         /* window sizes are encoded as log2(bytes) - 15 */
#define LINK_PHY_UP         (1u << 4)
#define LINK_DATA_UP        (1u << 5)
#define MIB_SHIFT           20
#define MIB_LOW_BITS        0xfff      /* the low 12 bits of a MiB number... */
#define MIB_HIGH_SHIFT      12         /* ...and the rest, in another register */
#define OUT_BASE_LIMIT_MASK 0xfff0fff0u /* the base's low bits at 15:4, the limit's at 31:20 */
#define BRIDGE_WINDOW_BITS  0xfff0     /* a bridge window register: address bits 31:20, in 15:4 */
#define BRIDGE_NO_PREFETCH  0x0000fff0 /* base 0xfff0 above limit 0: no prefetchable window */
#define COMMAND_MEMORY      (1u << 1)
#define COMMAND_BUS_MASTER  (1u << 2)  /* a bridge passes DMA up only with this */

#define AFTER_RESET_MS      100 /* PCIe: wait this long after PERST# before using the link */
#define LINK_TRIES          20  /* then look every 5 ms, for up to 100 ms more */
#define LINK_TRY_MS         5

/* The VL805: device 0 on bus 1, the only one on the link. */
#define VL805_BUS              1
#define VL805_FIRMWARE_VERSION 0x50       /* in its configuration space; 0: none running */
#define TAG_NOTIFY_XHCI_RESET  0x00030058 /* "load the VL805's firmware" (Pi firmware) */
#define FIRMWARE_WAIT_MS       100

static uint32_t read32(uint64_t offset)
{
    return *(volatile uint32_t *)(BOARD_PCIE_CONTROLLER + offset);
}

static void write32(uint64_t offset, uint32_t value)
{
    *(volatile uint32_t *)(BOARD_PCIE_CONTROLLER + offset) = value;
}

/* Change some bits of a register, keep the others. */
static void change(uint64_t offset, uint32_t clear, uint32_t set)
{
    write32(offset, (read32(offset) & ~clear) | set);
}

static void pause_ms(unsigned int ms)
{
    uint64_t end = read_sysreg(cntpct_el0) + read_sysreg(cntfrq_el0) * ms / 1000;
    while (read_sysreg(cntpct_el0) < end) {
    }
}

uint64_t board_pcie_config(uint32_t bus, uint32_t device, uint32_t function)
{
    if (device != 0 || bus > VL805_BUS || (bus == 0 && function != 0)) {
        return 0; /* bus 0 is the controller alone; a PCIe link has one device */
    }
    if (bus == 0) {
        return BOARD_PCIE_CONTROLLER; /* its own registers start with its configuration space */
    }
    write32(CONFIG_INDEX, bus << 20 | device << 15 | function << 12);
    return BOARD_PCIE_CONTROLLER + CONFIG_DATA;
}

/* Step 5: newer Pis keep the VL805's firmware in their boot EEPROM, and
 * the GPU loads it on request (older ones have it in the VL805's own
 * EEPROM: then it's already running, and we don't ask). */
static void load_vl805_firmware(void)
{
    static uint32_t message[8] __attribute__((aligned(16)));
    uint64_t vl805 = board_pcie_config(VL805_BUS, 0, 0);
    if (*(volatile uint32_t *)(vl805 + VL805_FIRMWARE_VERSION) == 0) {
        message[0] = 7 * sizeof(uint32_t);
        message[1] = MAILBOX_REQUEST;
        message[2] = TAG_NOTIFY_XHCI_RESET;
        message[3] = sizeof(uint32_t); /* room for the value */
        message[4] = 0;
        message[5] = VL805_BUS << 20;  /* where the VL805 is: bus 1, device 0 */
        message[6] = 0;                /* the end tag */
        if (mailbox_call(message) != 0) {
            kprintf("pcie: the GPU didn't load the VL805's firmware\n");
        }
        for (int ms = 0; ms < FIRMWARE_WAIT_MS; ms++) {
            vl805 = board_pcie_config(VL805_BUS, 0, 0); /* the GPU used the index too */
            if (*(volatile uint32_t *)(vl805 + VL805_FIRMWARE_VERSION) != 0) {
                break;
            }
            pause_ms(1);
        }
    }
    kprintf("pcie: VL805 USB controller, firmware %08x\n",
            *(volatile uint32_t *)(vl805 + VL805_FIRMWARE_VERSION));
}

int board_pcie_start(const char **problem)
{
    /* QEMU's raspi4b has no PCIe controller: there, reading one faults. */
    if (probe_read32(BOARD_PCIE_CONTROLLER + RESETS) == PROBE_NOTHING) {
        *problem = "no PCIe controller answered";
        return -1;
    }
    /* 1. Hold everything in reset, then let the controller (not the link) go. */
    change(RESETS, 0, RESET_CONTROLLER | RESET_PERST);
    pause_ms(1);
    change(RESETS, RESET_CONTROLLER, 0);
    change(HARD_DEBUG, SERDES_POWER_DOWN, 0);
    pause_ms(1);

    /* 2. Inbound: PCIe 0..4 GiB is RAM 0..4 GiB; the other two windows off. */
    change(MISC_CTRL, MISC_BURST_MASK | MISC_RAM_SIZE_MASK,
           MISC_RAM_ACCESS | MISC_MISSING_IS_ONES | SIZE_4GIB << MISC_RAM_SIZE_SHIFT);
    write32(IN_RAM_WINDOW_LOW, 0 | SIZE_4GIB); /* PCIe address 0, 4 GiB */
    write32(IN_RAM_WINDOW_HIGH, 0);
    change(IN_GISB_WINDOW, WINDOW_SIZE_MASK, 0);
    change(IN_SCB_WINDOW, WINDOW_SIZE_MASK, 0);
    change(RC_ENDIAN, 0xc, 0);
    /* Outbound: the CPU window's first and last MiB, split over registers. */
    uint64_t first_mib = (BOARD_PCIE_WINDOW + BOARD_PCIE_CPU_OFFSET) >> MIB_SHIFT;
    uint64_t last_mib = first_mib + (BOARD_PCIE_WINDOW_SIZE >> MIB_SHIFT) - 1;
    write32(OUT_PCIE_LOW, (uint32_t)BOARD_PCIE_WINDOW);
    write32(OUT_PCIE_HIGH, (uint32_t)((uint64_t)BOARD_PCIE_WINDOW >> 32));
    change(OUT_CPU_BASE_LIMIT, OUT_BASE_LIMIT_MASK,
           (uint32_t)(last_mib & MIB_LOW_BITS) << 20 | (uint32_t)(first_mib & MIB_LOW_BITS) << 4);
    change(OUT_CPU_BASE_HIGH, 0xff, (uint32_t)(first_mib >> MIB_HIGH_SHIFT));
    change(OUT_CPU_LIMIT_HIGH, 0xff, (uint32_t)(last_mib >> MIB_HIGH_SHIFT));

    /* 3. Let go of PERST#: the VL805 starts, and the link trains. */
    change(RESETS, RESET_PERST, 0);
    pause_ms(AFTER_RESET_MS);
    uint32_t up = LINK_PHY_UP | LINK_DATA_UP;
    for (int tries = 0; (read32(LINK_STATE) & up) != up; tries++) {
        if (tries == LINK_TRIES) {
            kprintf("pcie: no link (state %08x)\n", read32(LINK_STATE));
            *problem = "the PCIe link didn't come up";
            return -1;
        }
        pause_ms(LINK_TRY_MS);
    }
    uint32_t link = *(volatile uint16_t *)(BOARD_PCIE_CONTROLLER + RC_LINK_STATUS);
    kprintf("pcie: link up, gen %u x%u\n", link & 0xf, (link >> 4) & 0x3f);

    /* 4. The controller is a bridge: bus 0 above it, bus 1 (and only that)
     * below, and the memory window passed down. No I/O or prefetchable
     * window (a base above its limit means "none"). */
    write32(RC_BUS_NUMBERS, 1u << 16 | 1u << 8 | 0);
    write32(RC_MEMORY_WINDOW,
            (uint32_t)((BOARD_PCIE_WINDOW + BOARD_PCIE_WINDOW_SIZE - 1) >> 16 & BRIDGE_WINDOW_BITS)
                    << 16 |
                (uint32_t)(BOARD_PCIE_WINDOW >> 16 & BRIDGE_WINDOW_BITS));
    write32(RC_PREFETCH_WINDOW, BRIDGE_NO_PREFETCH);
    write32(RC_IO_WINDOW, 0xf0);
    change(RC_COMMAND, 0, COMMAND_MEMORY | COMMAND_BUS_MASTER);

    /* 5. */
    load_vl805_firmware();
    return 0;
}
