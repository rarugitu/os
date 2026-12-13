/*
 * rpi4.c — the Raspberry Pi 4's side of the board interface (board/board.h)
 *
 * Compared to QEMU's virt machine, the Pi needs two extra things:
 *
 *   1. Connecting the UART to the pins. Each GPIO pin can do one of several
 *      jobs ("functions"). GPIO 14 and 15 start as plain inputs. We switch
 *      them to "alternate function 0" (ALT0), which on these two pins means
 *      "UART0 transmit" and "UART0 receive". That's pins 8 and 10 on the
 *      40-pin header, where the USB-to-serial adapter is wired.
 *
 *   2. Rebooting without PSCI. The Pi's firmware offers no "please reset"
 *      call, so we use the watchdog (drivers/watchdog.c).
 *
 * Read next: drivers/watchdog.c.
 * Reference: "BCM2711 ARM Peripherals", chapter 5 (GPIO).
 */
#include <stdint.h>

#include "board/board.h"
#include "drivers/uart.h"
#include "drivers/watchdog.h"

/* GPIO register offsets from BOARD_GPIO_BASE. */
#define GPFSEL1                0x04 /* function select for GPIO 10..19, 3 bits per pin */
#define GPIO_PUP_PDN_CNTRL_REG0 0xe4 /* pull-up/down for GPIO 0..15, 2 bits per pin */

#define GPFSEL_BITS_PER_PIN  3
#define GPFSEL_MASK          7U
#define GPFSEL_ALT0          4U /* 0b100: alternate function 0 */
#define PULL_BITS_PER_PIN    2
#define PULL_MASK            3U
#define PULL_NONE            0U /* no pull-up or pull-down resistor */

#define UART_TX_PIN 14
#define UART_RX_PIN 15

const char board_name[] = "rpi4";

static volatile uint32_t *gpio_register(uint32_t offset)
{
    return (volatile uint32_t *)(BOARD_GPIO_BASE + offset);
}

/* Give a pin from GPIO 10..19 the function "function", and switch off its pull resistor. */
static void gpio_set_function(unsigned int pin, uint32_t function)
{
    unsigned int select_shift = (pin - 10) * GPFSEL_BITS_PER_PIN;
    uint32_t select = *gpio_register(GPFSEL1);
    select &= ~(GPFSEL_MASK << select_shift);
    select |= function << select_shift;
    *gpio_register(GPFSEL1) = select;

    unsigned int pull_shift = pin * PULL_BITS_PER_PIN;
    uint32_t pull = *gpio_register(GPIO_PUP_PDN_CNTRL_REG0);
    pull &= ~(PULL_MASK << pull_shift);
    pull |= PULL_NONE << pull_shift;
    *gpio_register(GPIO_PUP_PDN_CNTRL_REG0) = pull;
}

/* In cpu/boot.S: sleep forever with wfi. */
extern char park_core[];

/*
 * The other three cores wait in the firmware's loop: wfe ("wait for event"),
 * then check the spin table for an address to jump to. On a real chip wfe
 * sleeps, but QEMU wakes it at once, so each waiting core used a whole host
 * CPU (PRD 0011). We give them park_core instead, where they sleep with wfi.
 * Caches are still off here, so the cores see the write in memory; sev
 * ("send event") wakes them to look.
 */
static void park_other_cores(void)
{
    for (int core = 1; core < BOARD_CORES; core++) { /* core 0 is us */
        uint64_t slot = BOARD_SPIN_TABLE + (uint64_t)core * sizeof(uint64_t);
        /* One str instruction, not a C pointer: GCC rejects pointers into the
         * first 4 KiB, which it takes for mistakes (NULL plus something). */
        __asm__ volatile("str %0, [%1]" : : "r"((uint64_t)park_core), "r"(slot) : "memory");
    }
    __asm__ volatile("dsb sy\n\tsev");
}

void board_init(void)
{
    park_other_cores();
    gpio_set_function(UART_TX_PIN, GPFSEL_ALT0);
    gpio_set_function(UART_RX_PIN, GPFSEL_ALT0);
    uart_init();
}

__attribute__((noreturn)) void board_power_off(void)
{
    watchdog_halt();
}

__attribute__((noreturn)) void board_reset(void)
{
    watchdog_reset();
}
