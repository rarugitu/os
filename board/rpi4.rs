//! rpi4.rs — the Raspberry Pi 4 Model B (BCM2711 chip): its addresses, and its
//!           board functions
//!
//! The same CPU core as our QEMU target (a Cortex-A72), but a different memory
//! map: RAM starts at 0, and the devices live near the top of the first 4 GiB.
//! These are "ARM physical" addresses. Broadcom's datasheet lists "bus"
//! addresses (0x7Exx_xxxx) instead: replace 0x7E with 0xFE.
//!
//! Compared to QEMU's virt machine, the Pi needs two extra things:
//!
//!   1. Connecting the UART to the pins. Each GPIO pin can do one of several
//!      jobs ("functions"). GPIO 14 and 15 start as plain inputs. We switch
//!      them to "alternate function 0" (ALT0), which on these two pins means
//!      "UART0 transmit" and "UART0 receive". That's pins 8 and 10 on the
//!      40-pin header, where the USB-to-serial adapter is wired.
//!
//!   2. Rebooting without PSCI. The Pi's firmware offers no "please reset"
//!      call, so we use the watchdog (drivers/watchdog.rs).
//!
//! Memory map (the parts Heniek uses):
//!
//! ```text
//! 0x0000_0000  start of RAM; the firmware's spin table for the parked cores
//! 0x0008_0000  Heniek's kernel image is loaded here by the firmware
//! 0x0020_0000  user memory: the shell runs here (2 MiB)
//! 0xFD50_0000  the PCI Express controller (board/rpi4_pcie.rs)
//! 0xFE00_0000  start of the peripherals (24 MiB, up to 0xFF7F_FFFF)
//! 0xFE00_B880    the mailbox to the GPU: used to ask for a screen
//! 0xFE10_0000    power management: the watchdog, used to reboot
//! 0xFE20_0000    GPIO: which function each pin has
//! 0xFE20_1000    PL011 UART0: the serial console, on GPIO 14 and 15
//! 0x6_0000_0000  PCI Express devices' registers (1 GiB window): the USB
//!                controller (VL805) appears here
//! ```
//!
//! Read next: drivers/watchdog.rs.
//! Reference: "BCM2711 ARM Peripherals" (Raspberry Pi Ltd), chapters 5 and 11.

use super::ScreenSource;
use crate::cpu::boot::park_core;
use crate::drivers::{uart, watchdog};
use crate::lib::mmio::Registers;

pub const NAME: &str = "rpi4";

/// PL011 UART0 registers. The same UART chip as QEMU's virt machine.
pub const UART_BASE: u64 = 0xFE20_1000;

/// The UART's input clock in Hz. On the Pi it's set by the firmware; our
/// config.txt pins it to 48 MHz (init_uart_clock=48000000, PRD 0004 D2).
pub const UART_CLOCK: u64 = 48_000_000;

/// The mailbox between the ARM cores and the VideoCore GPU (drivers/mailbox.rs).
pub const MAILBOX_BASE: u64 = 0xFE00_B880;

/// The screen (PRD 0009): its framebuffer comes from the GPU, through the
/// mailbox (drivers/framebuffer.rs).
pub const SCREEN: Option<ScreenSource> = Some(ScreenSource::Mailbox);

/// GPIO registers: pin functions and pull-up/down resistors.
const GPIO_BASE: u64 = 0xFE20_0000;

/// Power management block, which holds the watchdog (drivers/watchdog.rs).
pub const WATCHDOG_BASE: u64 = 0xFE10_0000;

/// The device area the MMU maps for the kernel: all 24 MiB of peripherals, as
/// twelve 2 MiB blocks (PRD 0004 RPI-2a).
pub const DEVICE_BASE: u64 = 0xFE00_0000;
pub const DEVICE_SIZE: u64 = 0x0180_0000;

/// The "spin table": one 8-byte slot per core, core 0's first. The firmware
/// keeps cores 1-3 waiting in a loop that reads their slots (0xE0, 0xE8, 0xF0),
/// and jumps to the address one holds once it's not 0. As in the Pi's device
/// tree, "cpu-release-addr".
const SPIN_TABLE: u64 = 0xD8;
const CORES: u64 = 4;

/// The GIC-400 interrupt controller, a GICv2 (PRD 0011 GIC-3). It's just past
/// the device area, so drivers/gic.rs maps its CPU interface itself.
pub const GICD_BASE: Option<u64> = Some(0xFF84_1000);
pub const GICC_BASE: Option<u64> = Some(0xFF84_2000);
pub const GICR_BASE: Option<u64> = None;

/// PCI Express (PRD 0010 PCI-2). The USB sockets belong to a VL805 USB
/// controller on PCIe, which Heniek starts itself (board/rpi4_pcie.rs). The CPU
/// reaches PCIe addresses 0xC000_0000.. through its window at 0x6_0000_0000..
/// (1 GiB), as in the Pi's device tree. drivers/pci.rs gives the VL805's
/// registers the PCIe address PCIE_WINDOW; the CPU finds them PCIE_CPU_OFFSET
/// higher. There is no ECAM: board/rpi4_pcie.rs shows configuration space.
pub const PCIE_CONTROLLER: u64 = 0xFD50_0000;
pub const PCIE_ECAM: Option<u64> = None;
pub const PCIE_WINDOW: Option<u64> = Some(0xC000_0000);
pub const PCIE_WINDOW_SIZE: u64 = 0x4000_0000;
pub const PCIE_CPU_OFFSET: u64 = 0x6_0000_0000 - 0xC000_0000;

/// RAM: where it starts, and the part Heniek relies on (every Pi 4 has at least 1 GiB).
pub const RAM_BASE: u64 = 0x0000_0000;
pub const RAM_SIZE: u64 = 0x4000_0000;

/// An address the page tables leave unmapped, used by the data-abort test
/// (KERNEL_TEST=abort): just past the user block.
pub const UNMAPPED_ADDRESS: u64 = 0x0040_0000;

// GPIO register offsets from GPIO_BASE.
const GPFSEL1: u64 = 0x04; // function select for GPIO 10..19, 3 bits per pin
const GPIO_PUP_PDN_CNTRL_REG0: u64 = 0xe4; // pull-up/down for GPIO 0..15, 2 bits per pin

const GPFSEL_BITS_PER_PIN: u32 = 3;
const GPFSEL_MASK: u32 = 7;
const GPFSEL_ALT0: u32 = 4; // 0b100: alternate function 0
const PULL_BITS_PER_PIN: u32 = 2;
const PULL_MASK: u32 = 3;
const PULL_NONE: u32 = 0; // no pull-up or pull-down resistor

const UART_TX_PIN: u32 = 14;
const UART_RX_PIN: u32 = 15;

// SAFETY: the BCM2711's GPIO block is at this address (datasheet, chapter 5).
const GPIO: Registers = unsafe { Registers::new(GPIO_BASE) };

/// Give a pin from GPIO 10..19 the function `function`, and switch off its pull resistor.
fn gpio_set_function(pin: u32, function: u32) {
    let select_shift = (pin - 10) * GPFSEL_BITS_PER_PIN;
    let select = GPIO.read32(GPFSEL1) & !(GPFSEL_MASK << select_shift);
    GPIO.write32(GPFSEL1, select | function << select_shift);

    let pull_shift = pin * PULL_BITS_PER_PIN;
    let pull = GPIO.read32(GPIO_PUP_PDN_CNTRL_REG0) & !(PULL_MASK << pull_shift);
    GPIO.write32(GPIO_PUP_PDN_CNTRL_REG0, pull | PULL_NONE << pull_shift);
}

/// The other three cores wait in the firmware's loop: wfe ("wait for event"),
/// then check the spin table for an address to jump to. On a real chip wfe
/// sleeps, but QEMU wakes it at once, so each waiting core used a whole host
/// CPU (PRD 0011). We give them park_core (cpu/boot.rs) instead, where they
/// sleep with wfi. Caches are still off here, so the cores see the write in
/// memory; sev ("send event") wakes them to look.
fn park_other_cores() {
    for core in 1..CORES {
        // core 0 is us
        let slot = SPIN_TABLE + core * 8;
        // One str instruction rather than a Rust pointer write: the slots are
        // in the first 4 KiB of memory, where a pointer looks like a mistake
        // (null plus something) to the compiler's checks.
        // SAFETY: the firmware reserved these slots for exactly this.
        unsafe {
            core::arch::asm!("str {}, [{}]", in(reg) park_core as *const () as usize, in(reg) slot,
                             options(nostack));
        }
    }
    // SAFETY: a barrier and an event signal change no state of ours.
    unsafe { core::arch::asm!("dsb sy", "sev", options(nostack)) };
}

/// Prepare the board's devices; afterwards the UART can be used.
pub fn init() {
    park_other_cores();
    gpio_set_function(UART_TX_PIN, GPFSEL_ALT0);
    gpio_set_function(UART_RX_PIN, GPFSEL_ALT0);
    uart::init();
}

/// "Switch off": the firmware's halt mode, through the watchdog.
pub fn power_off() -> ! {
    watchdog::halt();
}

/// Restart the board, through the watchdog.
pub fn reset() -> ! {
    watchdog::reset();
}
