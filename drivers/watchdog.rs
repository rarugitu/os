//! watchdog.rs — resetting a Raspberry Pi with the Broadcom watchdog
//!
//! A "watchdog" is a countdown timer that resets the machine when it reaches
//! zero. Normally software keeps restarting the countdown to prove it's still
//! alive. We use it the other way round: start a very short countdown on
//! purpose and let it fire. That's how the Pi reboots, because it has no PSCI
//! firmware to ask (QEMU's virt machine does: board/psci.rs).
//!
//! The watchdog lives in the "power management" (PM) block. Its registers are
//! guarded by a password: every write must carry 0x5A in the top byte, or the
//! hardware ignores it. That stops a random stray write from rebooting the board.
//!
//! Powering off works through the same reset. A Pi can't switch its own power
//! off, but the firmware checks a "partition" number we leave in PM_RSTS.
//! Partition 63 means "don't boot, just halt", which is how Linux powers off a
//! Pi too. On QEMU's raspi4b machine (with -no-reboot), any reset ends QEMU.
//!
//! Only built for BOARD=rpi4.
//!
//! Read next: board/rpi4.rs, which uses these functions.
//! Reference: Linux, drivers/watchdog/bcm2835_wdt.c (there's no public datasheet).

use crate::board;
use crate::lib::mmio::Registers;

// Register offsets from board::WATCHDOG_BASE.
const PM_RSTC: u64 = 0x1c; // reset control: what happens when the countdown ends
const PM_RSTS: u64 = 0x20; // reset status: also carries the boot partition number
const PM_WDOG: u64 = 0x24; // the countdown, in ticks of about 16 microseconds

const PM_PASSWORD: u32 = 0x5a00_0000; // must be in every write
const PM_RSTC_WRCFG_MASK: u32 = 0x0000_0030; // the "what to do" field of PM_RSTC
const PM_RSTC_FULL_RESET: u32 = 0x0000_0020; // ...set to "reset everything"
const PM_RSTS_PARTITION_63: u32 = 0x0000_0555; // partition 63 ("halt"), spread over every other bit
const WATCHDOG_SHORT_TICKS: u32 = 10; // fire after ~160 microseconds

// SAFETY: the Pi's power management block is at this address (board/rpi4.rs).
const PM: Registers = unsafe { Registers::new(board::WATCHDOG_BASE) };

fn start_short_countdown() -> ! {
    PM.write32(PM_WDOG, PM_PASSWORD | WATCHDOG_SHORT_TICKS);
    let control = PM.read32(PM_RSTC) & !PM_RSTC_WRCFG_MASK;
    PM.write32(PM_RSTC, PM_PASSWORD | control | PM_RSTC_FULL_RESET);
    crate::cpu::halt(); // wait here for the reset
}

/// Restart the whole board, like pressing a reset button.
pub fn reset() -> ! {
    start_short_countdown();
}

/// Reset into the firmware's "halt" mode: the board stops and waits (power-off).
pub fn halt() -> ! {
    // Keep the other status bits, and set the partition to 63. Reading without
    // the password and writing with it is the documented pattern.
    let status = PM.read32(PM_RSTS) & !PM_PASSWORD;
    PM.write32(PM_RSTS, PM_PASSWORD | status | PM_RSTS_PARTITION_63);
    start_short_countdown();
}
