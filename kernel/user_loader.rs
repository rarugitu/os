//! user_loader.rs — putting the shell into user memory, starting it, and
//!                  starting it again after it exits or crashes
//!
//! Where does the shell come from? It's built as a separate program
//! (build/<board>/user.elf, linked at the user memory address by user/user.ld),
//! turned into raw bytes (user.bin), and those bytes are glued into the kernel
//! image by `include_bytes!` below. So when Heniek boots, the shell is already
//! in memory, just not in the right place.
//!
//! Starting it (USR-3):
//!   1. wipe the whole 2 MiB user area, so nothing from a previous run (or
//!      from the kernel) is left behind, and the program's .bss is zero,
//!   2. copy the program's bytes to the start of the area,
//!   3. make sure the CPU will fetch the new instructions (cache maintenance),
//!   4. set the timer for the tick that lets Ctrl+C stop it (PRD 0011),
//!   5. jump to it at EL0 with its stack at the top of the area.
//!
//! If the program breaks a rule or exits, we print one line and do it all
//! again (USR-4). The kernel never trusts anything the program left behind.
//!
//! Read next: cpu/usermode.rs (enter_user), then user/main.rs.

use crate::cpu::exceptions::{exception_class_name, TrapFrame};
use crate::cpu::mmu::{self, USER_MEMORY_SIZE};
use crate::cpu::usermode::enter_user;
use crate::cpu::{esr_exception_class, EC_DATA_ABORT_LOWER, EC_INSTRUCTION_ABORT_LOWER};
use crate::drivers::screen::{self, Colour};
use crate::idle;

/// The shell's bytes, inside the kernel image. The Makefile passes the file's
/// path in the HENIEK_USER_IMAGE environment variable while compiling, and
/// `include_bytes!` copies the whole file in, byte for byte, as read-only data.
static USER_IMAGE: &[u8] = include_bytes!(env!("HENIEK_USER_IMAGE"));

/// The program's state (SPSR) as it starts: bits [3:0] = 0 means EL0, and bits
/// [9:6] are the masks D, A, I, F. With a working GIC, I (the IRQ mask) is
/// clear, so the 1 ms tick can interrupt the program (PRD 0011 BRK-1).
const SPSR_EL0_MASKED: u64 = 0x3c0; // every interrupt masked
const SPSR_EL0_TICKING: u64 = 0x340; // everything but IRQs masked

/// Load the shell into user memory and jump to it at EL0. Never returns.
pub fn program_start() -> ! {
    let base = mmu::user_base();
    let size = USER_IMAGE.len();
    if size as u64 > USER_MEMORY_SIZE / 2 {
        panic!("the user program ({} bytes) is too big for user memory", size);
    }
    // SAFETY: user memory is ours to fill: a 2 MiB block, mapped, and no user
    // program runs while we do this.
    let memory = unsafe {
        core::slice::from_raw_parts_mut(base as *mut u8, USER_MEMORY_SIZE as usize)
    };
    memory.fill(0); // 1. a clean slate
    memory[..size].copy_from_slice(USER_IMAGE); // 2. load the program
    mmu::sync_instruction_cache(base, size as u64); // 3. see cpu/mmu.rs
    idle::user_tick(); // 4. the tick, for Ctrl+C
    let state = if idle::can_sleep() { SPSR_EL0_TICKING } else { SPSR_EL0_MASKED };
    // SAFETY: the program is loaded at its link address (user/user.ld).
    unsafe {
        enter_user(base, // 5. its first instruction...
                   base + USER_MEMORY_SIZE, // ...its stack, at the top
                   state)
    }
}

/// Ctrl+C stopped the program (PRD 0011 BRK-2): report it and start it again.
pub fn program_stopped() -> ! {
    kprint!("\n[stopped by Ctrl+C]\n");
    program_start();
}

/// The program called exit(code): report it and start it again.
pub fn program_exited(code: i32) -> ! {
    kprint!("[user exited: {}]\n", code);
    program_start();
}

/// The program broke the rules: report it and start it again.
pub fn program_fault(frame: &TrapFrame, esr: u64, fault_address: u64) -> ! {
    let ec = esr_exception_class(esr);
    screen::set_colour(Colour::Warning); // yellow on the screen (SCR-11)
    kprint!("\n[user fault: EC={:#04x} ({}) FAR=", ec, exception_class_name(ec));
    // FAR_EL1 only means something for memory faults; otherwise it holds
    // whatever an earlier fault left there, so we print "-" instead.
    if ec == EC_INSTRUCTION_ABORT_LOWER || ec == EC_DATA_ABORT_LOWER {
        kprint!("{:x}", fault_address);
    } else {
        kprint!("-");
    }
    kprint!(" ELR={:x}]\n", frame.elr);
    kprint!("[the kernel is fine; restarting the shell]\n");
    screen::set_colour(Colour::Normal);
    program_start();
}
