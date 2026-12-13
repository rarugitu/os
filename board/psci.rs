//! psci.rs — powering off and rebooting through PSCI firmware calls
//!
//! PSCI, the "Power State Coordination Interface", is a standard way for an ARM
//! operating system to ask the firmware to switch the machine off, reboot it,
//! or start more cores. We put a function number in x0 and execute a special
//! "call the firmware" instruction. Under a hypervisor (QEMU, Parallels) the
//! hypervisor plays the firmware's part.
//!
//! Which instruction to use (the "conduit") depends on the machine, so each
//! PSCI board says it with `psci_uses_smc()`:
//!
//!   smc  Secure Monitor Call  QEMU started at EL2; Parallels
//!   hvc  Hypervisor Call      QEMU started at EL1 (plain -M virt)
//!
//! The QEMU virt and Parallels boards both use this file; the Raspberry Pi has
//! no PSCI firmware and uses its watchdog instead (drivers/watchdog.rs).
//!
//! Read next: drivers/uart.rs.
//! Reference: Arm DEN0022 "Power State Coordination Interface", section 5.

use super::chosen::psci_uses_smc;

/// PSCI function numbers (from the PSCI specification, table 5).
const PSCI_SYSTEM_OFF: u64 = 0x8400_0008;
const PSCI_SYSTEM_RESET: u64 = 0x8400_0009;

/// Ask the firmware to perform a PSCI function. The function number goes in x0
/// (`inout("x0")` tells the compiler exactly which register). If the call works
/// it never returns.
fn psci_call(function: u64) {
    // SAFETY: these two functions only switch off or restart the machine.
    unsafe {
        if psci_uses_smc() {
            core::arch::asm!("smc #0", inout("x0") function => _, options(nostack));
        } else {
            core::arch::asm!("hvc #0", inout("x0") function => _, options(nostack));
        }
    }
}

/// Switch the machine off. On QEMU this ends the QEMU process.
pub fn power_off() -> ! {
    psci_call(PSCI_SYSTEM_OFF);
    panic!("PSCI SYSTEM_OFF returned");
}

/// Restart the machine from scratch.
pub fn reset() -> ! {
    psci_call(PSCI_SYSTEM_RESET);
    panic!("PSCI SYSTEM_RESET returned");
}
