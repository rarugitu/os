//! timer.rs — the CPU's own timer, used as an alarm clock (PRD 0011 TMR-1)
//!
//! Every Arm core has a "generic timer": a counter that ticks at a fixed rate
//! (CNTFRQ_EL0 ticks per second: 54 MHz on a Pi 4, 62.5 MHz in QEMU's Pi, 24
//! MHz in Parallels), and comparators on it. We use the EL1 virtual timer:
//! write how many ticks to wait into CNTV_TVAL_EL0, switch it on in
//! CNTV_CTL_EL0, and when the wait is over it raises its interrupt, number 27
//! (TIMER_PPI), at the interrupt controller (drivers/gic.rs).
//!
//! The interrupt is "level-triggered": it stays raised until the timer is set
//! again or switched off. So nothing needs to be acknowledged when the kernel
//! only used it to wake up (kernel/idle.rs).
//!
//! Read next: drivers/gic.rs, then kernel/idle.rs.
//! Reference: Arm ARM, D11.2 (the generic timer).

use crate::cpu::{isb, read_sysreg, write_sysreg};

pub const TIMER_PPI: u32 = 27; // the EL1 virtual timer's interrupt, the same on every core
const TIMER_ENABLE: u64 = 1; // CNTV_CTL_EL0 bit 0: counting, interrupt when it's over
pub const MICROSECONDS: u64 = 1_000_000;

/// Raise the timer's interrupt `microseconds` from now.
pub fn wake_in(microseconds: u64) {
    // SAFETY: the timer is ours alone; setting it only schedules an interrupt.
    unsafe {
        write_sysreg!(cntv_tval_el0, read_sysreg!(cntfrq_el0) * microseconds / MICROSECONDS);
        write_sysreg!(cntv_ctl_el0, TIMER_ENABLE);
    }
    isb();
}

/// Switch it off: its interrupt goes away with it.
pub fn stop() {
    // SAFETY: as above.
    unsafe { write_sysreg!(cntv_ctl_el0, 0) };
    isb();
}
