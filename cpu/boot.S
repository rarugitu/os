/*
 * boot.S — the very first instructions Heniek runs after power-on
 *
 * When QEMU (or the Raspberry Pi firmware) starts Heniek, it loads our image
 * into memory and jumps to _start with almost nothing set up: no stack, no
 * zeroed variables, maybe even the "wrong" privilege level. C code can't run
 * like that, so this file prepares the bare minimum and then calls kmain().
 *
 * The steps, in order (PRD 0001, "Boot flow"):
 *   1. Park every core except core 0 (BOOT-2).
 *   2. If we were started at EL2 (hypervisor level), drop to EL1, the
 *      kernel's level (BOOT-3).
 *   3. Put the CPU control register SCTLR_EL1 into a known, simple state.
 *   4. Point the stack pointer at our stack (BOOT-4).
 *   5. Zero the .bss section (BOOT-5).
 *   6. Install the exception vector table (EXC-1).
 *   7. Call kmain(boot_el, x0 as we found it) in kernel/main.c.
 *
 * Words you'll meet:
 *   EL     Exception Level: the CPU's privilege level. EL0 = user programs,
 *          EL1 = OS kernel, EL2 = hypervisor, EL3 = secure firmware.
 *   .bss   the part of memory holding C globals that have no initial value;
 *          C promises they start at zero, so *we* must zero them.
 *   x0-x30 the 31 general-purpose 64-bit registers; sp is the stack pointer.
 *
 * Read next: kernel/main.c (kmain), then cpu/vectors.S.
 * Reference: Arm ARM, D1.2 "Exception levels" and D1.6 "Exception return".
 */

/* Constants used below. Each is explained where it's defined. */

/* SCTLR_EL1 (System Control Register for EL1): we write a value with only the
 * "reserved, must be 1" bits set (bits 29, 28, 23, 22, 20, 11). That means:
 * MMU off, caches off, alignment checks off, little-endian. Simple and known. */
.equ SCTLR_EL1_RESERVED_ONES, 0x30d00800

/* HCR_EL2 (Hypervisor Configuration Register), bit 31 "RW": when set, EL1
 * runs in 64-bit (AArch64) mode instead of 32-bit mode. */
.equ HCR_EL2_RW_AARCH64, (1 << 31)

/* CNTHCTL_EL2 bits 0 and 1 let EL1 read the system timer's counter and use
 * its timer without trapping to EL2. We need the counter for `uptime`. */
.equ CNTHCTL_EL2_EL1_TIMER_ACCESS, 0x3

/* SPSR_EL2 (Saved Program Status Register): the state `eret` will switch to.
 * 0x3c5 = binary 1111000101:
 *   bits [9:6] = 1111  mask (block) all four interrupt types (D, A, I, F)
 *   bits [3:0] = 0101  "EL1h": EL1, using EL1's own stack pointer (SP_EL1) */
.equ SPSR_EL1H_INTERRUPTS_MASKED, 0x3c5

    /* Put _start in its own section so linker.ld can place it first in the
     * image: the firmware jumps to the very first byte. (BOOT-1) */
    .section .text.boot, "ax"
    .global _start
_start:
    /* Whoever started us may have left something in x0. From the EFI loader
     * it's the address of a boot info record (efi/boot_info.h); elsewhere a
     * device tree address, or 0. Keep it in x20 for kmain (PRD 0009 PAR-3). */
    mov     x20, x0

    /* ---- Step 1: only core 0 continues (BOOT-2) ----------------------
     * On a multi-core chip, every core may start running this code.
     * Heniek is single-core, so the others go to sleep forever.
     * MPIDR_EL1 (Multiprocessor Affinity Register): its lowest byte (Aff0)
     * is this core's number within its cluster. */
    mrs     x1, mpidr_el1           // x1 = which core am I?
    and     x1, x1, #0xff           // keep only the core number (Aff0)
    cbnz    x1, park_core           // not core 0? go to sleep

    /* ---- Step 2: get to EL1 (BOOT-3) ---------------------------------
     * QEMU's "virt" machine starts us at EL1 already. The Raspberry Pi
     * (and QEMU with virtualization=on) starts us at EL2. We remember the
     * starting level in x19 (a register the C compiler won't clobber), so
     * kmain can print it and the board code can choose how to call the
     * firmware. */
    mrs     x19, CurrentEL          // CurrentEL holds the level in bits [3:2]
    lsr     x19, x19, #2            // shift right so x19 = 0, 1, 2 or 3
    cmp     x19, #2
    b.ne    in_el1                  // already at EL1: skip the EL2 setup

    /* We are at EL2. Configure what EL1 will look like, then "return"
     * into it with eret. There is no real call to return from: we fake
     * one by filling in where to go (ELR_EL2) and in what state (SPSR_EL2). */
    mov     x1, #HCR_EL2_RW_AARCH64
    msr     hcr_el2, x1             // EL1 will run in 64-bit mode
    mov     x1, #CNTHCTL_EL2_EL1_TIMER_ACCESS
    msr     cnthctl_el2, x1         // EL1 may read the timer counter
    msr     cntvoff_el2, xzr        // no offset on the virtual counter
    mov     x1, #SPSR_EL1H_INTERRUPTS_MASKED
    msr     spsr_el2, x1            // after eret: EL1h, interrupts masked
    adr     x1, in_el1
    msr     elr_el2, x1             // after eret: continue at in_el1
    eret                            // "return" from EL2 into EL1

in_el1:
    /* ---- Step 3: a known CPU configuration ---------------------------
     * Firmware may leave SCTLR_EL1 in any state. Set it explicitly: MMU
     * off, caches off. (M3 turns the MMU on later, from C.) */
    ldr     x1, =SCTLR_EL1_RESERVED_ONES
    msr     sctlr_el1, x1
    /* Two more registers whose start-up value is "unknown" on real chips.
     * Zero means: user programs (EL0) may not use the timer registers
     * (CNTKCTL_EL1) or the performance counters (PMUSERENR_EL0). */
    msr     cntkctl_el1, xzr
    msr     pmuserenr_el0, xzr
    isb                             // make sure the new settings are in effect

    /* ---- Step 4: a stack (BOOT-4) ------------------------------------
     * C functions keep local variables and return addresses on the stack.
     * The stack grows *down*, so sp starts at the top. linker.ld reserves
     * the memory and defines __kernel_stack_top. */
    ldr     x1, =__kernel_stack_top
    mov     sp, x1

    /* ---- Step 5: zero .bss (BOOT-5) ----------------------------------
     * Write zeros from __bss_start up to __bss_end, 16 bytes at a time
     * (linker.ld aligns both ends to 16 bytes). xzr always reads as zero. */
    ldr     x1, =__bss_start
    ldr     x2, =__bss_end
zero_bss_loop:
    cmp     x1, x2
    b.hs    zero_bss_done           // reached the end? (hs = "higher or same")
    stp     xzr, xzr, [x1], #16     // store two zero words, then x1 += 16
    b       zero_bss_loop
zero_bss_done:

    /* ---- Step 6: exception vectors (EXC-1) ---------------------------
     * VBAR_EL1 (Vector Base Address Register) tells the CPU where to jump
     * when something exceptional happens: a crash, or later a system call.
     * The table itself is in cpu/vectors.S. */
    ldr     x1, =exception_vectors
    msr     vbar_el1, x1
    isb

    /* ---- Step 7: into C ----------------------------------------------
     * By the AArch64 calling convention, the first argument goes in x0,
     * the second in x1. */
    mov     x0, x19                 // kmain(boot_el, boot_info_address)
    mov     x1, x20
    bl      kmain                   // bl = "branch with link" (a call)

    /* kmain should never return. If it does, fall through and sleep.
     * wfi, not wfe: no interrupt is ever sent to a parked core, so it sleeps
     * for good. (QEMU treats wfe as "yield": a core in a wfe loop uses a
     * whole host CPU; PRD 0011.) board/rpi4.c sends the Pi's other cores here. */
    .global park_core
park_core:
    wfi                             // Wait For Interrupt: low-power sleep
    b       park_core               // woke up anyway? sleep again
