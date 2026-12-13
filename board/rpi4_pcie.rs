//! rpi4_pcie.rs — switching on the Raspberry Pi 4's PCI Express (PRD 0010 PCI-2, PCI-3)
//!
//! The Pi 4's USB sockets aren't wired to its main chip. They belong to a
//! VL805, a separate USB controller chip, joined to the BCM2711 by one lane
//! of PCI Express. Nobody switches that link on for us, so before USB can
//! work, we do:
//!
//! ```text
//! 1. reset the PCIe controller, and the link (PERST#, PCIe's reset wire)
//! 2. tell the controller how addresses cross the link, both ways:
//!      outbound  the CPU's 0x6_0000_0000.. is PCIe address 0xC000_0000..
//!                (drivers/pci.rs puts the VL805's registers there)
//!      inbound   PCIe addresses 0..4 GiB are RAM addresses 0..4 GiB
//!                (so the VL805 finds our rings at their real addresses)
//! 3. let go of PERST#, and wait for the link to come up ("train")
//! 4. set up the controller's own bridge to bus 1, where the VL805 is
//! 5. ask the GPU firmware to load the VL805's firmware into it: on newer
//!    Pis that firmware lives in the Pi's boot EEPROM, not in the VL805
//!
//! CPU ──► PCIe controller (bus 0) ══ one PCIe lane ══► VL805 (bus 1) ──► USB sockets
//! ```
//!
//! Configuration space isn't ECAM here. One 4 KiB window shows the function
//! an index register picks: `config()` picks it and returns the window, so
//! drivers/pci.rs scans just as it does elsewhere.
//!
//! Broadcom hasn't published this controller's registers. The offsets and the
//! order below come from reading Linux's pcie-brcmstb.c driver and the Pi's
//! device tree, and are written here in our own words (PRD 0010 T2).
//! All of this runs once at boot, before the MMU is on. QEMU's raspi4b has
//! no PCIe controller at all: a probe (cpu/vectors.rs) notices that first.
//!
//! Read next: drivers/pci.rs, which then finds the VL805 on bus 1.
//! Reference: PCI Express Base Specification, 6.6.1 (100 ms after reset) and
//!            7.5.1.3 (a bridge's bus numbers and windows).

use super::{PCIE_CONTROLLER, PCIE_CPU_OFFSET, PCIE_WINDOW, PCIE_WINDOW_SIZE};
use crate::cpu::probe_read32;
use crate::drivers::mailbox::{self, MAILBOX_REQUEST, MESSAGE_WORDS, Message};
use crate::drivers::timer::pause_ms;
use crate::lib::mmio::Registers;

// The controller's own configuration space (it's a PCI-to-PCI bridge).
const RC_COMMAND: u64 = 0x0004;
const RC_BUS_NUMBERS: u64 = 0x0018; // primary, secondary and subordinate bus
const RC_IO_WINDOW: u64 = 0x001c;
const RC_MEMORY_WINDOW: u64 = 0x0020; // base and limit, address bits 31:20
const RC_PREFETCH_WINDOW: u64 = 0x0024;
const RC_LINK_STATUS: u64 = 0x00be; // in its PCI Express capability
const RC_ENDIAN: u64 = 0x0188; // bits 3:2; 0 = little endian
// The controller's other registers.
const MISC_CTRL: u64 = 0x4008;
const OUT_PCIE_LOW: u64 = 0x400c; // outbound window: its PCIe address
const OUT_PCIE_HIGH: u64 = 0x4010;
const IN_GISB_WINDOW: u64 = 0x402c; // inbound windows ("RC_BAR1-3"): size in bits 4:0
const IN_RAM_WINDOW_LOW: u64 = 0x4034;
const IN_RAM_WINDOW_HIGH: u64 = 0x4038;
const IN_SCB_WINDOW: u64 = 0x403c;
const LINK_STATE: u64 = 0x4068;
const OUT_CPU_BASE_LIMIT: u64 = 0x4070; // outbound window: CPU address, in MiB
const OUT_CPU_BASE_HIGH: u64 = 0x4080;
const OUT_CPU_LIMIT_HIGH: u64 = 0x4084;
const HARD_DEBUG: u64 = 0x4204;
const CONFIG_DATA: u64 = 0x8000; // the window onto the picked function
const CONFIG_INDEX: u64 = 0x9000; // picks it: bus << 20 | device << 15 | function << 12
const RESETS: u64 = 0x9210;

const RESET_PERST: u32 = 1 << 0; // PERST#: 1 = the link (and the VL805) held in reset
const RESET_CONTROLLER: u32 = 1 << 1;
const SERDES_POWER_DOWN: u32 = 1 << 27; // the link's transceiver, switched off
const MISC_RAM_ACCESS: u32 = 1 << 12; // devices may reach RAM
const MISC_MISSING_IS_ONES: u32 = 1 << 13; // reading a missing device gives all ones
const MISC_BURST_MASK: u32 = 3 << 20; // 0: 128-byte bursts
const MISC_RAM_SIZE_SHIFT: u32 = 27; // how much RAM the inbound window covers
const MISC_RAM_SIZE_MASK: u32 = 0x1f << MISC_RAM_SIZE_SHIFT;
const WINDOW_SIZE_MASK: u32 = 0x1f;
const SIZE_4GIB: u32 = 17; // window sizes are encoded as log2(bytes) - 15
const ENDIAN_MASK: u32 = 0xc;
const LINK_PHY_UP: u32 = 1 << 4;
const LINK_DATA_UP: u32 = 1 << 5;
const MIB_SHIFT: u64 = 20;
const MIB_LOW_BITS: u64 = 0xfff; // the low 12 bits of a MiB number...
const MIB_HIGH_SHIFT: u64 = 12; // ...and the rest, in another register
const MIB_HIGH_MASK: u32 = 0xff;
const OUT_BASE_LIMIT_MASK: u32 = 0xfff0_fff0; // the base's low bits at 15:4, the limit's at 31:20
const BRIDGE_WINDOW_BITS: u64 = 0xfff0; // a bridge window register: address bits 31:20, in 15:4
const BRIDGE_NO_PREFETCH: u32 = 0x0000_fff0; // base 0xfff0 above limit 0: no prefetchable window
const BRIDGE_NO_IO: u32 = 0xf0; // the same for the I/O window
const COMMAND_MEMORY: u32 = 1 << 1;
const COMMAND_BUS_MASTER: u32 = 1 << 2; // a bridge passes DMA up only with this
const INDEX_BUS_SHIFT: u32 = 20;
const INDEX_DEVICE_SHIFT: u32 = 15;
const INDEX_FUNCTION_SHIFT: u32 = 12;

const AFTER_RESET_MS: u64 = 100; // PCIe: wait this long after PERST# before using the link
const LINK_TRIES: u32 = 20; // then look every 5 ms, for up to 100 ms more
const LINK_TRY_MS: u64 = 5;

// The VL805: device 0 on bus 1, the only one on the link.
const VL805_BUS: u32 = 1;
const VL805_FIRMWARE_VERSION: u64 = 0x50; // in its configuration space; 0: none running
const TAG_NOTIFY_XHCI_RESET: u32 = 0x0003_0058; // "load the VL805's firmware" (Pi firmware)
const FIRMWARE_WAIT_MS: u32 = 100;

/// The PCIe window's PCIe address: the Pi always has one (board/rpi4.rs).
const WINDOW: u64 = PCIE_WINDOW.unwrap();

// SAFETY: the BCM2711's PCIe controller is at this address (board/rpi4.rs).
const PCIE: Registers = unsafe { Registers::new(PCIE_CONTROLLER) };

/// Change some bits of a register, keep the others.
fn change(offset: u64, clear: u32, set: u32) {
    PCIE.write32(offset, (PCIE.read32(offset) & !clear) | set);
}

/// Where function `function` of device `device` on bus `bus` shows its
/// configuration space; None if there's no such function. (Bus 1's goes
/// through the shared window, so only one can be looked at at a time.)
pub fn config(bus: u32, device: u32, function: u32) -> Option<u64> {
    if device != 0 || bus > VL805_BUS || (bus == 0 && function != 0) {
        return None; // bus 0 is the controller alone; a PCIe link has one device
    }
    if bus == 0 {
        return Some(PCIE_CONTROLLER); // its own registers start with its configuration space
    }
    PCIE.write32(CONFIG_INDEX, bus << INDEX_BUS_SHIFT | device << INDEX_DEVICE_SHIFT
        | function << INDEX_FUNCTION_SHIFT);
    Some(PCIE_CONTROLLER + CONFIG_DATA)
}

/// The VL805's firmware version (0: none running). Picked afresh each time:
/// the GPU uses the index register too.
fn vl805_firmware() -> u32 {
    let _ = config(VL805_BUS, 0, 0); // picks the VL805: its window is CONFIG_DATA
    PCIE.read32(CONFIG_DATA + VL805_FIRMWARE_VERSION)
}

/// Step 5: newer Pis keep the VL805's firmware in their boot EEPROM, and
/// the GPU loads it on request (older ones have it in the VL805's own
/// EEPROM: then it's already running, and we don't ask).
fn load_vl805_firmware() {
    if vl805_firmware() == 0 {
        let mut message = Message([0; MESSAGE_WORDS]);
        message.0[..7].copy_from_slice(&[
            7 * 4, // the message's size in bytes
            MAILBOX_REQUEST,
            TAG_NOTIFY_XHCI_RESET,
            4,                           // room for the value
            0,
            VL805_BUS << INDEX_BUS_SHIFT, // where the VL805 is: bus 1, device 0
            0,                           // the end tag
        ]);
        if mailbox::call(&mut message).is_err() {
            kprint!("pcie: the GPU didn't load the VL805's firmware\n");
        }
        for _ in 0..FIRMWARE_WAIT_MS {
            if vl805_firmware() != 0 {
                break;
            }
            pause_ms(1);
        }
    }
    kprint!("pcie: VL805 USB controller, firmware {:08x}\n", vl805_firmware());
}

/// Steps 1 to 5. Err says what went wrong (drivers/usb.rs prints it).
pub fn start() -> Result<(), &'static str> {
    // QEMU's raspi4b has no PCIe controller: there, reading one faults.
    if probe_read32(PCIE_CONTROLLER + RESETS).is_none() {
        return Err("no PCIe controller answered");
    }
    // 1. Hold everything in reset, then let the controller (not the link) go.
    change(RESETS, 0, RESET_CONTROLLER | RESET_PERST);
    pause_ms(1);
    change(RESETS, RESET_CONTROLLER, 0);
    change(HARD_DEBUG, SERDES_POWER_DOWN, 0);
    pause_ms(1);

    // 2. Inbound: PCIe 0..4 GiB is RAM 0..4 GiB; the other two windows off.
    change(MISC_CTRL, MISC_BURST_MASK | MISC_RAM_SIZE_MASK,
           MISC_RAM_ACCESS | MISC_MISSING_IS_ONES | SIZE_4GIB << MISC_RAM_SIZE_SHIFT);
    PCIE.write32(IN_RAM_WINDOW_LOW, SIZE_4GIB); // PCIe address 0, 4 GiB
    PCIE.write32(IN_RAM_WINDOW_HIGH, 0);
    change(IN_GISB_WINDOW, WINDOW_SIZE_MASK, 0);
    change(IN_SCB_WINDOW, WINDOW_SIZE_MASK, 0);
    change(RC_ENDIAN, ENDIAN_MASK, 0);
    // Outbound: the CPU window's first and last MiB, split over registers.
    let first_mib = (WINDOW + PCIE_CPU_OFFSET) >> MIB_SHIFT;
    let last_mib = first_mib + (PCIE_WINDOW_SIZE >> MIB_SHIFT) - 1;
    PCIE.write32(OUT_PCIE_LOW, WINDOW as u32);
    PCIE.write32(OUT_PCIE_HIGH, (WINDOW >> 32) as u32);
    change(OUT_CPU_BASE_LIMIT, OUT_BASE_LIMIT_MASK,
           ((last_mib & MIB_LOW_BITS) as u32) << 20 | ((first_mib & MIB_LOW_BITS) as u32) << 4);
    change(OUT_CPU_BASE_HIGH, MIB_HIGH_MASK, (first_mib >> MIB_HIGH_SHIFT) as u32);
    change(OUT_CPU_LIMIT_HIGH, MIB_HIGH_MASK, (last_mib >> MIB_HIGH_SHIFT) as u32);

    // 3. Let go of PERST#: the VL805 starts, and the link trains.
    change(RESETS, RESET_PERST, 0);
    pause_ms(AFTER_RESET_MS);
    let up = LINK_PHY_UP | LINK_DATA_UP;
    let mut tries = 0;
    while PCIE.read32(LINK_STATE) & up != up {
        if tries == LINK_TRIES {
            kprint!("pcie: no link (state {:08x})\n", PCIE.read32(LINK_STATE));
            return Err("the PCIe link didn't come up");
        }
        pause_ms(LINK_TRY_MS);
        tries += 1;
    }
    // A 16-bit register, read as one (Registers only has 32-bit reads).
    // SAFETY: inside the controller's configuration space, which is there (probed above).
    let link = unsafe { core::ptr::read_volatile((PCIE_CONTROLLER + RC_LINK_STATUS) as *const u16) };
    kprint!("pcie: link up, gen {} x{}\n", link & 0xf, (link >> 4) & 0x3f);

    // 4. The controller is a bridge: bus 0 above it, bus 1 (and only that)
    // below, and the memory window passed down. No I/O or prefetchable
    // window (a base above its limit means "none").
    PCIE.write32(RC_BUS_NUMBERS, 1 << 16 | 1 << 8);
    PCIE.write32(RC_MEMORY_WINDOW, (((WINDOW + PCIE_WINDOW_SIZE - 1) >> 16 & BRIDGE_WINDOW_BITS) as u32)
        << 16 | (WINDOW >> 16 & BRIDGE_WINDOW_BITS) as u32);
    PCIE.write32(RC_PREFETCH_WINDOW, BRIDGE_NO_PREFETCH);
    PCIE.write32(RC_IO_WINDOW, BRIDGE_NO_IO);
    change(RC_COMMAND, 0, COMMAND_MEMORY | COMMAND_BUS_MASTER);

    // 5.
    load_vl805_firmware();
    Ok(())
}
