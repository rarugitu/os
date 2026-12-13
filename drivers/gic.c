/*
 * gic.c — the interrupt controller, just enough to hear the timer (PRD 0011 GIC-1 to GIC-4)
 *
 * Devices don't interrupt a CPU core directly. Their signals go to the GIC,
 * the "generic interrupt controller", which decides which ones reach which
 * core, and in what order. Every signal has a number ("INTID"):
 *
 *   0-15     SGIs, one core poking another             (not used)
 *   16-31    PPIs, private to each core: 27 is its timer   ← the one we use
 *   32-1019  SPIs, shared devices: UART, USB, ...      (not used yet)
 *   1020+    special: "nothing after all"
 *
 * Each interrupt is switched on or off, has a priority (lower = more
 * urgent), and a core only hears interrupts more urgent than its "priority
 * mask". Heniek switches on exactly one: the timer's. Everything else is
 * switched off first, whatever the firmware left on.
 *
 * An interrupt that reached the core stays "pending" at the GIC until the
 * core acknowledges it ("which one?", IAR) and finishes it ("done", EOIR).
 * On QEMU the timer's interrupt also goes away when the timer is set again,
 * but in Parallels it stays until acknowledged, and then every wfi returns
 * at once. So the idle loop acknowledges it every time (gic_clear_pending).
 *
 * Two generations of GIC matter here, set up differently:
 *
 *   GICv2 (QEMU virt by default; the Pi 4's GIC-400):
 *     distributor     memory: which interrupts are on, their priorities
 *     CPU interface   memory, per core: "which one?" (IAR), "done" (EOIR)
 *   GICv3 (Parallels; QEMU virt with gic-version=3):
 *     distributor     memory: the shared interrupts, and the switch to v3 mode
 *     redistributor   memory, one per core: its private interrupts (our timer)
 *     CPU interface   system registers (ICC_...), no longer memory
 *
 * Where the GIC is comes from the board header, or from ACPI's MADT table
 * via the EFI loader (Parallels, QEMU with edk2). Like PCI, this runs once
 * before the MMU is on. Afterwards only the CPU interface is used, by the
 * interrupt handler, so only GICv2's needs mapping.
 *
 * Read next: kernel/idle.c, which sleeps until the timer's interrupt.
 * Reference: Arm GIC Architecture Specification v3/v4 (IHI 0069), chapters
 *            11-12; GIC v2 (IHI 0048B), chapter 4.
 */
#include <stdint.h>

#include "drivers/gic.h"
#include "drivers/timer.h"
#include "board/board.h"
#include "cpu/cpu.h"
#include "cpu/mmu.h"
#include "efi/boot_info.h"
#include "kernel/kernel.h"

/* The distributor, and the private-interrupt registers that look like it
 * (GICv3 has those in the redistributor's second frame). One bit or one
 * byte per interrupt. */
#define GICD_CTLR          0x0000
#define GICD_TYPER         0x0004 /* read only to see whether anything answers */
#define GROUP              0x0080 /* 1 = group 1: the group a non-secure OS handles */
#define ENABLE_SET         0x0100
#define ENABLE_CLEAR       0x0180    /* 1 = switch this one off */
#define TYPER_LINES        0x1f      /* GICD_TYPER: (words of 32 interrupts) - 1 */
#define GICR_CTLR_BUSY     (1u << 3) /* GICR_CTLR "RWP": a write still taking effect */
#define ALL_ONES           0xffffffffu
#define MAX_PENDING        32        /* gic_clear_pending gives up after this many */
#define PRIORITY           0x0400
#define CTLR_GROUPS        3u        /* enable groups 0 and 1 (a non-secure OS sees only 1) */
#define CTLR_V3_ROUTING    (1u << 4) /* GICv3: "ARE", affinity routing, the v3 way */
#define CTLR_BUSY          (1u << 31) /* GICv3: "RWP", a write still taking effect */
#define TIMER_PRIORITY     0x80
#define PRIORITY_MASK      0xf0      /* hear everything more urgent than this */
/* The GICv2 CPU interface. */
#define GICC_CTLR          0x0000
#define GICC_PMR           0x0004
#define GICC_IAR           0x000c
#define GICC_EOIR          0x0010
#define GICC_SIZE          0x2000
#define GICC_ID_MASK       0x3ff
/* GICv3 redistributors: one after another, one per core. */
#define GICR_TYPER         0x0008    /* 64 bits: the core's affinity (63:32), "last" (bit 4) */
#define GICR_WAKER         0x0014
#define GICR_PRIVATE       0x10000   /* the second 64 KiB frame: the SGI and PPI registers */
#define GICR_SIZE          0x20000   /* two frames per core... */
#define GICR_VLPI_SIZE     0x20000   /* ...and two more if TYPER bit 1 ("VLPIS") */
#define TYPER_VLPIS        (1u << 1)
#define TYPER_LAST         (1u << 4)
#define WAKER_SLEEP        (1u << 1) /* "ProcessorSleep": we clear it to wake the core's part */
#define WAKER_ASLEEP       (1u << 2) /* "ChildrenAsleep": cleared once it's awake */
#define MAX_CORES          64
#define MPIDR_AFF0_TO_2    0xffffff  /* MPIDR_EL1: which core this is, three bytes... */
#define MPIDR_AFF3         0xff      /* ...and a fourth one, in bits 39:32 */
#define WAIT_LOOPS         1000000
#define ICC_ID_MASK        0xffffff
#define SRE_ON             1u        /* ICC_SRE_EL1: use the system register interface */
/* The GICv3 CPU interface's system registers, by their encodings, since
 * assemblers don't all know their names. ICC(...) lets the name expand first. */
#define ICC_SRE_EL1        S3_0_C12_C12_5
#define ICC_PMR_EL1        S3_0_C4_C6_0
#define ICC_IGRPEN1_EL1    S3_0_C12_C12_7
#define ICC_IAR1_EL1       S3_0_C12_C12_0
#define ICC_EOIR1_EL1      S3_0_C12_C12_1
#define ICC_READ(reg)      read_sysreg(reg)
#define ICC_WRITE(reg, v)  write_sysreg(reg, v)
#define ISR_IRQ            (1u << 7) /* ISR_EL1: an IRQ is waiting */
#define ID_GIC_SHIFT       24 /* ID_AA64PFR0_EL1 bits 27:24: a GICv3 interface in this core */

static int version;   /* 2 or 3, once started */
static uint64_t gicc; /* GICv2: the CPU interface */

static uint32_t read32(uint64_t address)
{
    return *(volatile uint32_t *)address;
}

static void write32(uint64_t address, uint32_t value)
{
    *(volatile uint32_t *)address = value;
}

static void write8(uint64_t address, uint8_t value)
{
    *(volatile uint8_t *)address = value;
}

/* Wait until none of `bits` is set any more; -1 if that takes too long. */
static int wait_for_clear(uint64_t address, uint32_t bits)
{
    for (int i = 0; i < WAIT_LOOPS; i++) {
        if (!(read32(address) & bits)) {
            return 0;
        }
    }
    return -1;
}

/* Switch the timer's interrupt on, with its priority, in a block of
 * per-interrupt registers (GICv2's distributor, GICv3's redistributor).
 * GICv3's ICC_IAR1 answers only for "group 1", so there it goes in group 1.
 * GICv2 we leave alone: the Pi's firmware already put everything in group 1,
 * and on QEMU group 0 is what a GICv2 without security hands to IRQs. */
/* Switch off every interrupt in `words` x 32 of them, from `registers`. */
static void disable_all(uint64_t registers, uint32_t words)
{
    for (uint32_t i = 0; i < words; i++) {
        write32(registers + ENABLE_CLEAR + i * 4, ALL_ONES);
    }
}

static void enable_timer(uint64_t registers, int group1)
{
    if (group1) {
        write32(registers + GROUP, read32(registers + GROUP) | 1u << TIMER_PPI);
    }
    write8(registers + PRIORITY + TIMER_PPI, TIMER_PRIORITY);
    write32(registers + ENABLE_SET, 1u << TIMER_PPI);
}

static int start_v2(uint64_t gicd)
{
    if (!gicc) {
        return -1;
    }
    write32(gicd + GICD_CTLR, CTLR_GROUPS);
    disable_all(gicd, (read32(gicd + GICD_TYPER) & TYPER_LINES) + 1);
    enable_timer(gicd, 0);
    write32(gicc + GICC_PMR, PRIORITY_MASK);
    write32(gicc + GICC_CTLR, CTLR_GROUPS);
    mmu_add_region(gicc, GICC_SIZE, MMU_DEVICE); /* the interrupt handler uses it */
    return 0;
}

static int start_v3(uint64_t gicd, uint64_t gicr)
{
    if (!gicr || probe_read32(gicr + GICR_TYPER) == PROBE_NOTHING) {
        return -1;
    }
    /* Find our core's redistributor: its affinity matches our MPIDR's. */
    uint64_t mpidr = read_sysreg(mpidr_el1);
    uint64_t me = (mpidr & MPIDR_AFF0_TO_2) | ((mpidr >> 32) & MPIDR_AFF3) << 24; /* Aff3.2.1.0 */
    for (int core = 0;; core++) {
        uint64_t typer = *(volatile uint64_t *)(gicr + GICR_TYPER);
        if (typer >> 32 == me) {
            break;
        }
        if ((typer & TYPER_LAST) || core == MAX_CORES) {
            return -1;
        }
        gicr += GICR_SIZE + ((typer & TYPER_VLPIS) ? GICR_VLPI_SIZE : 0);
    }
    /* The distributor: v3 routing first, then the groups on. */
    if (!(read32(gicd + GICD_CTLR) & CTLR_V3_ROUTING)) {
        write32(gicd + GICD_CTLR, CTLR_V3_ROUTING);
        wait_for_clear(gicd + GICD_CTLR, CTLR_BUSY);
    }
    write32(gicd + GICD_CTLR, read32(gicd + GICD_CTLR) | CTLR_GROUPS);
    disable_all(gicd, (read32(gicd + GICD_TYPER) & TYPER_LINES) + 1); /* shared ones */
    wait_for_clear(gicd + GICD_CTLR, CTLR_BUSY);
    /* Wake our redistributor, and switch the timer on there. */
    write32(gicr + GICR_WAKER, read32(gicr + GICR_WAKER) & ~WAKER_SLEEP);
    if (wait_for_clear(gicr + GICR_WAKER, WAKER_ASLEEP) != 0) {
        return -1;
    }
    disable_all(gicr + GICR_PRIVATE, 1); /* this core's own, 0-31 */
    wait_for_clear(gicr, GICR_CTLR_BUSY);
    enable_timer(gicr + GICR_PRIVATE, 1);
    /* The CPU interface, through system registers. */
    ICC_WRITE(ICC_SRE_EL1, ICC_READ(ICC_SRE_EL1) | SRE_ON);
    __asm__ volatile("isb");
    if (!(ICC_READ(ICC_SRE_EL1) & SRE_ON)) {
        return -1; /* not allowed to (EL2 didn't let us) */
    }
    ICC_WRITE(ICC_PMR_EL1, PRIORITY_MASK);
    ICC_WRITE(ICC_IGRPEN1_EL1, 1);
    __asm__ volatile("isb");
    return 0;
}

/* Does the timer's interrupt really reach this core? Set the timer to go off
 * now and watch ISR_EL1, which shows a waiting interrupt even while
 * interrupts are masked. If it never comes, the idle loop's wfi would sleep
 * forever, so it's better to know now. */
static int timer_reaches_us(void)
{
    timer_wake_in(0);
    for (int i = 0; i < WAIT_LOOPS; i++) {
        if (read_sysreg(isr_el1) & ISR_IRQ) {
            timer_stop();
            gic_clear_pending(); /* or it stays pending, in Parallels */
            return 0;
        }
    }
    timer_stop();
    return -1;
}

int gic_init(void)
{
    uint64_t gicd = 0, gicr = 0;
    int found_version = 0;
    const char *source = "";
    const struct boot_info *info = boot_info();
    if (info && info->gicd) { /* from ACPI's MADT, via the EFI loader */
        gicd = info->gicd;
        gicc = info->gicc;
        gicr = info->gicr;
        found_version = (int)info->gic_version;
        source = " (from ACPI's MADT)";
    } else {
#ifdef BOARD_GICD_BASE
        gicd = BOARD_GICD_BASE;
        gicc = BOARD_GICC_BASE;
#ifdef BOARD_GICR_BASE
        gicr = BOARD_GICR_BASE;
#endif
#endif
    }
    /* Not told which version (0)? GICv3 if this core has its interface and
     * we know where redistributors are; otherwise GICv2. */
    if (found_version < 2) {
        found_version = (read_sysreg(id_aa64pfr0_el1) >> ID_GIC_SHIFT & 0xf) && gicr ? 3 : 2;
    }
    int started = -1;
    if (gicd && probe_read32(gicd + GICD_TYPER) != PROBE_NOTHING) {
        started = found_version >= 3 ? start_v3(gicd, gicr) : start_v2(gicd);
    }
    if (started != 0) {
        kprintf("idle: no interrupt controller found, polling\n");
        return -1;
    }
    version = found_version >= 3 ? 3 : 2; /* gic_acknowledge needs it from here on */
    if (timer_reaches_us() != 0) {
        version = 0;
        kprintf("idle: the timer's interrupt doesn't arrive, polling\n");
        return -1;
    }
    kprintf("GIC: v%d at 0x%08lx%s, the CPU sleeps when idle\n", version, gicd, source);
    return 0;
}

uint32_t gic_acknowledge(void)
{
    if (version == 3) {
        return (uint32_t)ICC_READ(ICC_IAR1_EL1) & ICC_ID_MASK;
    }
    return read32(gicc + GICC_IAR) & GICC_ID_MASK;
}

void gic_clear_pending(void)
{
    for (int i = 0; i < MAX_PENDING; i++) { /* a limit, in case one keeps coming back */
        uint32_t interrupt = gic_acknowledge();
        if (interrupt >= GIC_SPECIAL) {
            return; /* nothing (more) waiting */
        }
        gic_end(interrupt);
    }
}

void gic_end(uint32_t interrupt)
{
    if (version == 3) {
        ICC_WRITE(ICC_EOIR1_EL1, interrupt);
        __asm__ volatile("isb");
    } else {
        write32(gicc + GICC_EOIR, interrupt);
    }
}
