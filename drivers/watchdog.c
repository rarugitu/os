/*
 * watchdog.c — resetting a Raspberry Pi with the Broadcom watchdog
 *
 * A "watchdog" is a countdown timer that resets the machine when it reaches
 * zero. Normally software keeps restarting the countdown to prove it's
 * still alive. We use it the other way round: start a very short countdown
 * on purpose and let it fire. That's how the Pi reboots, because it has no
 * PSCI firmware to ask (QEMU's virt machine does: board/qemu-virt.c).
 *
 * The watchdog lives in the "power management" (PM) block. Its registers
 * are guarded by a password: every write must carry 0x5A in the top byte,
 * or the hardware ignores it. That stops a random stray write from
 * rebooting the board.
 *
 * Powering off works through the same reset. A Pi can't switch its own
 * power off, but the firmware checks a "partition" number we leave in
 * PM_RSTS. Partition 63 means "don't boot, just halt", which is how Linux
 * powers off a Pi too. On QEMU's raspi4b machine (with -no-reboot), any
 * reset ends QEMU.
 *
 * Read next: board/rpi4.c, which uses these functions.
 * Reference: Linux, drivers/watchdog/bcm2835_wdt.c (there's no public datasheet).
 */
#include <stdint.h>

#include "drivers/watchdog.h"
#include "board/board.h"
#include "cpu/cpu.h"

/* Register offsets from BOARD_WATCHDOG_BASE. */
#define PM_RSTC 0x1c /* reset control: what happens when the countdown ends */
#define PM_RSTS 0x20 /* reset status: also carries the boot partition number */
#define PM_WDOG 0x24 /* the countdown, in ticks of about 16 microseconds */

#define PM_PASSWORD           0x5a000000U /* must be in every write */
#define PM_RSTC_WRCFG_MASK    0x00000030U /* the "what to do" field of PM_RSTC */
#define PM_RSTC_FULL_RESET    0x00000020U /* ...set to "reset everything" */
#define PM_RSTS_PARTITION_63  0x00000555U /* partition 63 ("halt"), spread over every other bit */
#define WATCHDOG_SHORT_TICKS  10          /* fire after ~160 microseconds */

static volatile uint32_t *pm_register(uint32_t offset)
{
    return (volatile uint32_t *)(BOARD_WATCHDOG_BASE + offset);
}

static __attribute__((noreturn)) void start_short_countdown(void)
{
    *pm_register(PM_WDOG) = PM_PASSWORD | WATCHDOG_SHORT_TICKS;
    uint32_t control = *pm_register(PM_RSTC) & ~PM_RSTC_WRCFG_MASK;
    *pm_register(PM_RSTC) = PM_PASSWORD | control | PM_RSTC_FULL_RESET;
    halt(); /* wait here for the reset */
}

__attribute__((noreturn)) void watchdog_reset(void)
{
    start_short_countdown();
}

__attribute__((noreturn)) void watchdog_halt(void)
{
    /* Keep the other status bits, and set the partition to 63. Reading
     * without the password and writing with it is the documented pattern. */
    uint32_t status = *pm_register(PM_RSTS) & ~PM_PASSWORD;
    *pm_register(PM_RSTS) = PM_PASSWORD | status | PM_RSTS_PARTITION_63;
    start_short_countdown();
}
