//! idle.rs — letting the CPU sleep while it waits, and stopping a runaway
//!           program with Ctrl+C (PRD 0011, M7)
//!
//! Until M7, Heniek waited for a key by asking "anything typed?" millions of
//! times a second: 100% of a core, all the time. Now it asks once, and if the
//! answer is no, it sleeps with `wfi` ("wait for interrupt") until the timer
//! wakes it 1 ms later, then asks again (IDLE-1):
//!
//! ```text
//! ask ── nothing ──> set the timer for 1 ms ──> wfi ... zzz ... ──┐
//!  ^                                                              │
//!  └──────────────────── the timer's interrupt ───────────────────┘
//! ```
//!
//! The kernel keeps interrupts masked (DAIF.I), so the interrupt is never
//! "taken": no handler runs, `wfi` just returns. Why poll every 1 ms rather
//! than have the keyboard and USB interrupt us? See PRD 0011 T8: one timer
//! interrupt is all it takes, and a person can't type faster than 1 ms.
//!
//! Step two: while a user program runs, interrupts are not masked, and the same
//! timer ticks every 1 ms (USER_TICK_US). Each tick jumps to the vector table's
//! "lower EL, IRQ" slot (cpu/vectors.rs), which saves the program's registers
//! and calls `handle_user_interrupt()` below. That looks for Ctrl+C and, if it's
//! there, stops the program, like a fault does. So a program stuck in a loop
//! (try the shell's `spin`) can be stopped without a reboot.
//!
//! The timer is always set when the kernel returns to the program: the
//! interrupt handler sets it again, and so does `cpu_idle()` when it wakes up.
//! A system call that doesn't sleep leaves it as it was.
//!
//! Read next: drivers/gic.rs (how the interrupt gets to us), drivers/timer.rs.
//! Reference: Arm ARM, C6.2.355 (WFI), D1.3.6 (interrupt masking).

use crate::console;
use crate::cpu::exceptions::TrapFrame;
use crate::cpu::read_sysreg;
use crate::drivers::gic::{self, GIC_SPECIAL};
use crate::drivers::timer::{self, TIMER_PPI};
use crate::lib::global::Global;
use crate::user_loader;

const IDLE_TICK_US: u64 = 1000; // how long to sleep before looking again (0011 D2)
/// How often to look for Ctrl+C (and read the USB devices) while a program
/// runs. As often as when idle: each tick reads one report per mouse, and
/// Parallels' mouse queues every move as its own report, so a slower tick fell
/// behind and the pointer lagged while `spin` ran. ~1,000 short interrupts a
/// second cost a program well under 1% of the CPU.
const USER_TICK_US: u64 = IDLE_TICK_US;
const PERMILLE: u64 = 1000;

/// The GIC works: wfi will wake up again.
static CAN_SLEEP: Global<bool> = Global::new(false);
/// Counter ticks spent asleep, for `info` (IDLE-4).
static IDLE_TICKS: Global<u64> = Global::new(0);

/// Find the interrupt controller, before the MMU is on.
pub fn init() {
    CAN_SLEEP.set(gic::init());
}

pub fn can_sleep() -> bool {
    CAN_SLEEP.get()
}

/// Set the timer for the 1 ms tick that lets Ctrl+C stop a user program.
pub fn user_tick() {
    if can_sleep() {
        timer::wake_in(USER_TICK_US);
    }
}

/// Sleep for up to 1 ms if we can, or return at once if not.
pub fn cpu_idle() {
    if !can_sleep() {
        return; // no interrupt controller: keep polling, as before M7 (IDLE-5)
    }
    let before = read_sysreg!(cntpct_el0);
    timer::wake_in(IDLE_TICK_US);
    // SAFETY: sleeping until an interrupt is pending changes no state.
    unsafe { core::arch::asm!("wfi", options(nomem, nostack)) };
    gic::clear_pending(); // "seen it": or wfi won't sleep next time (Parallels)
    let asleep = read_sysreg!(cntpct_el0) - before;
    IDLE_TICKS.set(IDLE_TICKS.get() + asleep);
    #[cfg(idle_debug)]
    debug::report(asleep);
    user_tick(); // ready for the program, when we return to it
}

/// How much of the time since boot was spent asleep, in tenths of a percent.
pub fn permille() -> u32 {
    let since_boot = read_sysreg!(cntpct_el0) - crate::boot_ticks();
    if since_boot == 0 { 0 } else { (IDLE_TICKS.get() * PERMILLE / since_boot) as u32 }
}

/// The program was interrupted (BRK-1). The kernel itself never is (BRK-4):
/// every exception masks interrupts, and the kernel never unmasks them.
/// Called from cpu/usermode.rs; the registers are saved in `_frame`, and stay
/// as they were.
pub extern "C" fn handle_user_interrupt(_frame: &mut TrapFrame) {
    let interrupt = gic::acknowledge();
    if interrupt >= GIC_SPECIAL {
        return; // "spurious": it went away before we asked. Nothing to finish.
    }
    gic::end(interrupt); // before anything else: the shell may restart below
    if interrupt != TIMER_PPI {
        return; // something the firmware left switched on: not ours
    }
    if console::take_ctrl_c() {
        user_loader::program_stopped(); // never returns
    }
    user_tick();
}

/// make IDLE_DEBUG=1: every 2 s, how the CPU spent them. Few wake-ups that
/// each sleep ~1 ms are what we want; short sleeps mean something wakes wfi
/// early, long awake times mean the work between sleeps is slow.
#[cfg(idle_debug)]
mod debug {
    use crate::cpu::read_sysreg;
    use crate::drivers::timer::MICROSECONDS;
    use crate::drivers::xhci;
    use crate::lib::global::Global;

    const REPORT_EVERY_S: u64 = 2;

    struct Totals {
        start: u64,
        slept: u64,
        sleeps: u64,
        events: u32,
    }
    static TOTALS: Global<Totals> = Global::new(Totals { start: 0, slept: 0, sleeps: 0, events: 0 });

    pub fn report(asleep: u64) {
        let now = read_sysreg!(cntpct_el0);
        let frequency = read_sysreg!(cntfrq_el0);
        let per_us = frequency / MICROSECONDS;
        TOTALS.with(|totals| {
            totals.sleeps += 1;
            totals.slept += asleep;
            if totals.start == 0 {
                totals.start = now;
            } else if now - totals.start >= REPORT_EVERY_S * frequency {
                let awake = now - totals.start - totals.slept;
                let events = xhci::events();
                kprint!("idle: {} sleeps in {} s, each {} us asleep and {} us awake, {} USB events\n",
                        totals.sleeps, REPORT_EVERY_S, totals.slept / totals.sleeps / per_us,
                        awake / totals.sleeps / per_us, events.wrapping_sub(totals.events));
                *totals = Totals { start: now, slept: 0, sleeps: 0, events };
            }
        });
    }
}
