//! gic.rs — the interrupt controller, just enough to hear the timer (PRD 0011 GIC-1 to GIC-4)
//!
//! Devices don't interrupt a CPU core directly. Their signals go to the GIC,
//! the "generic interrupt controller", which decides which ones reach which
//! core, and in what order. Every signal has a number ("INTID"):
//!
//! ```text
//! 0-15     SGIs, one core poking another             (not used)
//! 16-31    PPIs, private to each core: 27 is its timer   <- the one we use
//! 32-1019  SPIs, shared devices: UART, USB, ...      (not used yet)
//! 1020+    special: "nothing after all"
//! ```
//!
//! Each interrupt is switched on or off, has a priority (lower = more urgent),
//! and a core only hears interrupts more urgent than its "priority mask".
//! Heniek switches on exactly one: the timer's. Everything else is switched off
//! first, whatever the firmware left on.
//!
//! An interrupt that reached the core stays "pending" at the GIC until the
//! core acknowledges it ("which one?", IAR) and finishes it ("done", EOIR). On
//! QEMU the timer's interrupt also goes away when the timer is set again, but
//! in Parallels it stays until acknowledged, and then every wfi returns at
//! once. So the idle loop acknowledges it every time (`clear_pending`).
//!
//! Two generations of GIC matter here, set up differently:
//!
//! ```text
//! GICv2 (QEMU virt by default; the Pi 4's GIC-400):
//!   distributor     memory: which interrupts are on, their priorities
//!   CPU interface   memory, per core: "which one?" (IAR), "done" (EOIR)
//! GICv3 (Parallels; QEMU virt with gic-version=3):
//!   distributor     memory: the shared interrupts, and the switch to v3 mode
//!   redistributor   memory, one per core: its private interrupts (our timer)
//!   CPU interface   system registers (ICC_...), no longer memory
//! ```
//!
//! Where the GIC is comes from the board file, or from ACPI's MADT table via
//! the EFI loader (Parallels, QEMU with edk2). Like PCI, this runs once before
//! the MMU is on. Afterwards only the CPU interface is used, by the interrupt
//! handler, so only GICv2's needs mapping.
//!
//! Read next: kernel/idle.rs, which sleeps until the timer's interrupt.
//! Reference: Arm GIC Architecture Specification v3/v4 (IHI 0069), chapters
//!            11-12; GIC v2 (IHI 0048B), chapter 4.

use super::timer::{self, TIMER_PPI};
use crate::board;
use crate::boot_info;
use crate::cpu::mmu::{self, RegionKind};
use crate::cpu::{isb, probe_read32, read_sysreg, write_sysreg};
use crate::lib::global::Global;
use crate::lib::mmio::Registers;

/// Interrupt numbers from here up mean "none after all".
pub const GIC_SPECIAL: u32 = 1020;

// The distributor, and the private-interrupt registers that look like it
// (GICv3 has those in the redistributor's second frame). One bit or one byte
// per interrupt.
const GICD_CTLR: u64 = 0x0000;
const GICD_TYPER: u64 = 0x0004; // read only to see whether anything answers
const GROUP: u64 = 0x0080; // 1 = group 1: the group a non-secure OS handles
const ENABLE_SET: u64 = 0x0100;
const ENABLE_CLEAR: u64 = 0x0180; // 1 = switch this one off
const PRIORITY: u64 = 0x0400;
const TYPER_LINES: u32 = 0x1f; // GICD_TYPER: (words of 32 interrupts) - 1
const GICR_CTLR_BUSY: u32 = 1 << 3; // GICR_CTLR "RWP": a write still taking effect
const ALL_ONES: u32 = 0xffff_ffff;
const MAX_PENDING: usize = 32; // clear_pending gives up after this many
const CTLR_GROUPS: u32 = 3; // enable groups 0 and 1 (a non-secure OS sees only 1)
const CTLR_V3_ROUTING: u32 = 1 << 4; // GICv3: "ARE", affinity routing, the v3 way
const CTLR_BUSY: u32 = 1 << 31; // GICv3: "RWP", a write still taking effect
const TIMER_PRIORITY: u8 = 0x80;
const PRIORITY_MASK: u32 = 0xf0; // hear everything more urgent than this

// The GICv2 CPU interface.
const GICC_CTLR: u64 = 0x0000;
const GICC_PMR: u64 = 0x0004;
const GICC_IAR: u64 = 0x000c;
const GICC_EOIR: u64 = 0x0010;
const GICC_SIZE: u64 = 0x2000;
const GICC_ID_MASK: u32 = 0x3ff;

// GICv3 redistributors: one after another, one per core.
const GICR_TYPER: u64 = 0x0008; // 64 bits: the core's affinity (63:32), "last" (bit 4)
const GICR_CTLR: u64 = 0x0000;
const GICR_WAKER: u64 = 0x0014;
const GICR_PRIVATE: u64 = 0x10000; // the second 64 KiB frame: the SGI and PPI registers
const GICR_SIZE: u64 = 0x20000; // two frames per core...
const GICR_VLPI_SIZE: u64 = 0x20000; // ...and two more if TYPER bit 1 ("VLPIS")
const TYPER_VLPIS: u64 = 1 << 1;
const TYPER_LAST: u64 = 1 << 4;
const WAKER_SLEEP: u32 = 1 << 1; // "ProcessorSleep": we clear it to wake the core's part
const WAKER_ASLEEP: u32 = 1 << 2; // "ChildrenAsleep": cleared once it's awake
const MAX_CORES: usize = 64;
const MPIDR_AFF0_TO_2: u64 = 0xff_ffff; // MPIDR_EL1: which core this is, three bytes...
const MPIDR_AFF3: u64 = 0xff; // ...and a fourth one, in bits 39:32
const WAIT_LOOPS: usize = 1_000_000;
const ICC_ID_MASK: u64 = 0xff_ffff;
const SRE_ON: u64 = 1; // ICC_SRE_EL1: use the system register interface
const ISR_IRQ: u64 = 1 << 7; // ISR_EL1: an IRQ is waiting
const ID_GIC_SHIFT: u64 = 24; // ID_AA64PFR0_EL1 bits 27:24: a GICv3 interface in this core

// The GICv3 CPU interface's system registers are written by their encodings
// (S3_0_C12_C12_5 = ICC_SRE_EL1, ...), since assemblers don't all know their
// names:
//   ICC_SRE_EL1      S3_0_C12_C12_5   "use system registers"
//   ICC_PMR_EL1      S3_0_C4_C6_0     the priority mask
//   ICC_IGRPEN1_EL1  S3_0_C12_C12_7   group 1 on
//   ICC_IAR1_EL1     S3_0_C12_C12_0   "which one?"
//   ICC_EOIR1_EL1    S3_0_C12_C12_1   "done"

/// Which GIC we started: 2 or 3, or 0 if none.
static VERSION: Global<u32> = Global::new(0);
/// GICv2: the CPU interface.
static GICC: Global<u64> = Global::new(0);

/// Wait until none of `bits` is set any more; false if that takes too long.
fn wait_for_clear(registers: Registers, offset: u64, bits: u32) -> bool {
    (0..WAIT_LOOPS).any(|_| registers.read32(offset) & bits == 0)
}

/// Switch off every interrupt in `words` x 32 of them, in this block of
/// per-interrupt registers (GICv2's distributor, GICv3's redistributor).
fn disable_all(registers: Registers, words: u32) {
    for i in 0..words as u64 {
        registers.write32(ENABLE_CLEAR + i * 4, ALL_ONES);
    }
}

/// Switch the timer's interrupt on, with its priority. GICv3's ICC_IAR1 answers
/// only for "group 1", so there it goes in group 1. GICv2 we leave alone: the
/// Pi's firmware already put everything in group 1, and on QEMU group 0 is what
/// a GICv2 without security hands to IRQs.
fn enable_timer(registers: Registers, group1: bool) {
    if group1 {
        registers.set_bits32(GROUP, 1 << TIMER_PPI);
    }
    registers.write8(PRIORITY + TIMER_PPI as u64, TIMER_PRIORITY);
    registers.write32(ENABLE_SET, 1 << TIMER_PPI);
}

/// How many 32-interrupt words the distributor has.
fn distributor_words(gicd: Registers) -> u32 {
    (gicd.read32(GICD_TYPER) & TYPER_LINES) + 1
}

fn start_v2(gicd: Registers, gicc: u64) -> bool {
    if gicc == 0 {
        return false;
    }
    // SAFETY: the board file or ACPI's MADT says the CPU interface is here.
    let cpu_interface = unsafe { Registers::new(gicc) };
    gicd.write32(GICD_CTLR, CTLR_GROUPS);
    disable_all(gicd, distributor_words(gicd));
    enable_timer(gicd, false);
    cpu_interface.write32(GICC_PMR, PRIORITY_MASK);
    cpu_interface.write32(GICC_CTLR, CTLR_GROUPS);
    GICC.set(gicc);
    mmu::add_region(gicc, GICC_SIZE, RegionKind::Device); // the interrupt handler uses it
    true
}

fn start_v3(gicd: Registers, mut gicr: u64) -> bool {
    if gicr == 0 || probe_read32(gicr + GICR_TYPER).is_none() {
        return false;
    }
    // Find our core's redistributor: its affinity matches our MPIDR's.
    let mpidr = read_sysreg!(mpidr_el1);
    let me = (mpidr & MPIDR_AFF0_TO_2) | ((mpidr >> 32) & MPIDR_AFF3) << 24; // Aff3.2.1.0
    let mut core = 0;
    loop {
        // SAFETY: probed above, and each step stays inside the redistributors.
        let typer = unsafe { Registers::new(gicr) }.read64(GICR_TYPER);
        if typer >> 32 == me {
            break;
        }
        if typer & TYPER_LAST != 0 || core == MAX_CORES {
            return false;
        }
        gicr += GICR_SIZE + if typer & TYPER_VLPIS != 0 { GICR_VLPI_SIZE } else { 0 };
        core += 1;
    }
    // SAFETY: found above.
    let redistributor = unsafe { Registers::new(gicr) };
    // SAFETY: the redistributor's second frame follows its first.
    let private = unsafe { Registers::new(gicr + GICR_PRIVATE) };

    // The distributor: v3 routing first, then the groups on.
    if gicd.read32(GICD_CTLR) & CTLR_V3_ROUTING == 0 {
        gicd.write32(GICD_CTLR, CTLR_V3_ROUTING);
        wait_for_clear(gicd, GICD_CTLR, CTLR_BUSY);
    }
    gicd.set_bits32(GICD_CTLR, CTLR_GROUPS);
    disable_all(gicd, distributor_words(gicd)); // the shared ones
    wait_for_clear(gicd, GICD_CTLR, CTLR_BUSY);

    // Wake our redistributor, and switch the timer on there.
    redistributor.write32(GICR_WAKER, redistributor.read32(GICR_WAKER) & !WAKER_SLEEP);
    if !wait_for_clear(redistributor, GICR_WAKER, WAKER_ASLEEP) {
        return false;
    }
    disable_all(private, 1); // this core's own, 0-31
    wait_for_clear(redistributor, GICR_CTLR, GICR_CTLR_BUSY);
    enable_timer(private, true);

    // The CPU interface, through system registers.
    // SAFETY: turning on the system register interface and our own priority
    // mask and group only affects this core's interrupts, which are masked.
    unsafe {
        write_sysreg!(S3_0_C12_C12_5, read_sysreg!(S3_0_C12_C12_5) | SRE_ON);
        isb();
        if read_sysreg!(S3_0_C12_C12_5) & SRE_ON == 0 {
            return false; // not allowed to (EL2 didn't let us)
        }
        write_sysreg!(S3_0_C4_C6_0, PRIORITY_MASK);
        write_sysreg!(S3_0_C12_C12_7, 1);
    }
    isb();
    true
}

/// Does the timer's interrupt really reach this core? Set the timer to go off
/// now and watch ISR_EL1, which shows a waiting interrupt even while interrupts
/// are masked. If it never comes, the idle loop's wfi would sleep forever, so
/// it's better to know now.
fn timer_reaches_us() -> bool {
    timer::wake_in(0);
    let arrived = (0..WAIT_LOOPS).any(|_| read_sysreg!(isr_el1) & ISR_IRQ != 0);
    timer::stop();
    if arrived {
        clear_pending(); // or it stays pending, in Parallels
    }
    arrived
}

/// Find and start the GIC, and say so in a boot line. Before the MMU is on.
/// Returns true if the timer's interrupt now reaches this core.
pub fn init() -> bool {
    let mut source = "";
    let (gicd, gicc, gicr, mut version) = match boot_info::get().filter(|info| info.gicd != 0) {
        Some(info) => {
            source = " (from ACPI's MADT)"; // via the EFI loader
            (info.gicd, info.gicc, info.gicr, info.gic_version)
        }
        None => (
            board::GICD_BASE.unwrap_or(0),
            board::GICC_BASE.unwrap_or(0),
            board::GICR_BASE.unwrap_or(0),
            0,
        ),
    };
    // Not told which version (0)? GICv3 if this core has its interface and we
    // know where redistributors are; otherwise GICv2.
    if version < 2 {
        let has_v3_interface = (read_sysreg!(id_aa64pfr0_el1) >> ID_GIC_SHIFT) & 0xf != 0;
        version = if has_v3_interface && gicr != 0 { 3 } else { 2 };
    }
    let started = gicd != 0 && probe_read32(gicd + GICD_TYPER).is_some() && {
        // SAFETY: something answered at the distributor's address.
        let distributor = unsafe { Registers::new(gicd) };
        if version >= 3 { start_v3(distributor, gicr) } else { start_v2(distributor, gicc) }
    };
    if !started {
        kprint!("idle: no interrupt controller found, polling\n");
        return false;
    }
    VERSION.set(if version >= 3 { 3 } else { 2 }); // acknowledge needs it from here on
    if !timer_reaches_us() {
        VERSION.set(0);
        kprint!("idle: the timer's interrupt doesn't arrive, polling\n");
        return false;
    }
    kprint!("GIC: v{} at {:#010x}{}, the CPU sleeps when idle\n", VERSION.get(), gicd, source);
    true
}

/// In an interrupt handler: "which interrupt is it?" (this also marks it as
/// being handled).
pub fn acknowledge() -> u32 {
    if VERSION.get() == 3 {
        return (read_sysreg!(S3_0_C12_C12_0) & ICC_ID_MASK) as u32; // ICC_IAR1_EL1
    }
    // SAFETY: start_v2 checked the CPU interface and mapped it.
    unsafe { Registers::new(GICC.get()) }.read32(GICC_IAR) & GICC_ID_MASK
}

/// "Done with it."
pub fn end(interrupt: u32) {
    if VERSION.get() == 3 {
        // SAFETY: finishing an interrupt we acknowledged.
        unsafe { write_sysreg!(S3_0_C12_C12_1, interrupt) }; // ICC_EOIR1_EL1
        isb();
    } else {
        // SAFETY: as in acknowledge.
        unsafe { Registers::new(GICC.get()) }.write32(GICC_EOIR, interrupt);
    }
}

/// With interrupts masked (the kernel): acknowledge and finish whatever is
/// waiting, so the next wfi sleeps until something new comes (kernel/idle.rs).
pub fn clear_pending() {
    for _ in 0..MAX_PENDING {
        // a limit, in case one keeps coming back
        let interrupt = acknowledge();
        if interrupt >= GIC_SPECIAL {
            return; // nothing (more) waiting
        }
        end(interrupt);
    }
}
