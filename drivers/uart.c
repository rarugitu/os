/*
 * uart.c — driver for the ARM PL011 UART (the serial console)
 *
 * A UART (Universal Asynchronous Receiver/Transmitter) sends bytes one bit
 * at a time over a wire, and receives them the same way. It's how Heniek
 * talks to you: every character you see and type travels through it.
 * QEMU's "virt" machine and the Raspberry Pi both contain an ARM "PL011"
 * UART, so one driver serves both; only the address and the input clock
 * differ (BOARD_UART_BASE and BOARD_UART_CLOCK in board/<name>.h).
 *
 * The UART is controlled through "memory-mapped registers": special
 * addresses where reads and writes go to the device instead of to RAM.
 * Writing a byte to the Data Register sends it down the wire.
 *
 * We use "polling" (UART-3): before sending, we keep checking until the
 * transmit queue (FIFO, "first in, first out" buffer) has room; before
 * receiving, we keep checking until a byte is there. That wastes CPU time
 * compared to interrupts, but it's far simpler to understand.
 *
 * Read next: kernel/console.c, which builds kprintf() on uart_putc().
 * Reference: ARM PrimeCell UART (PL011) Technical Reference Manual, r1p5,
 *            chapter 3 "Programmers Model".
 */
#include <stdint.h>

#include "drivers/uart.h"
#include "board/board.h"

/* Register offsets from BOARD_UART_BASE (PL011 TRM, table 3-1). */
#define UART_DR   0x00 /* Data Register: write to send, read to receive */
#define UART_FR   0x18 /* Flag Register: is the UART busy? full? empty? */
#define UART_IBRD 0x24 /* Integer Baud Rate Divisor */
#define UART_FBRD 0x28 /* Fractional Baud Rate Divisor */
#define UART_LCRH 0x2c /* Line Control: data bits, parity, FIFOs */
#define UART_CR   0x30 /* Control Register: on/off, transmit/receive enable */
#define UART_IMSC 0x38 /* Interrupt Mask: which interrupts are enabled */
#define UART_ICR  0x44 /* Interrupt Clear */

/* Flag Register bits. */
#define UART_FR_BUSY (1U << 3) /* still sending: the last byte hasn't left yet */
#define UART_FR_RXFE (1U << 4) /* Receive FIFO Empty: nothing to read yet */
#define UART_FR_TXFF (1U << 5) /* Transmit FIFO Full: wait before sending more */

/* Line Control bits. */
#define UART_LCRH_FEN    (1U << 4) /* enable the FIFOs */
#define UART_LCRH_WLEN_8 (3U << 5) /* 8 data bits per character */

/* Control Register bits. */
#define UART_CR_UARTEN (1U << 0) /* UART on */
#define UART_CR_TXE    (1U << 8) /* transmitter on */
#define UART_CR_RXE    (1U << 9) /* receiver on */

#define UART_ICR_ALL 0x7ffU /* writing these bits clears every pending interrupt */

#define BAUD_RATE 115200U

/*
 * Access a UART register. "volatile" is essential: it tells the compiler
 * every read and write really must happen, exactly in program order,
 * because the "memory" here is a device, not ordinary RAM.
 */
static volatile uint32_t *uart_register(uint32_t offset)
{
    return (volatile uint32_t *)(BOARD_UART_BASE + offset);
}

void uart_init(void)
{
    /* 1. Let anything the firmware was still sending finish, then turn the
     *    UART off while we change its settings (the PL011 manual's order). */
    while (*uart_register(UART_FR) & UART_FR_BUSY) {
    }
    *uart_register(UART_CR) = 0;

    /* 2. Set the baud rate (bits per second). The UART divides its input
     *    clock by 16 * divisor, and the divisor has a 6-bit fraction:
     *        divisor = clock / (16 * baud)
     *    Working in 1/64ths to keep the fraction, with rounding:
     *        divisor_x64 = (4 * clock + baud / 2) / baud
     *    e.g. 48 MHz / (16 * 115200) = 26.04 -> IBRD = 26, FBRD = 3. */
    uint32_t divisor_x64 = (uint32_t)((4 * BOARD_UART_CLOCK + BAUD_RATE / 2) / BAUD_RATE);
    *uart_register(UART_IBRD) = divisor_x64 >> 6;   /* whole part */
    *uart_register(UART_FBRD) = divisor_x64 & 0x3f; /* fraction, in 64ths */

    /* 3. 8 data bits, no parity, 1 stop bit, FIFOs on (UART-5). */
    *uart_register(UART_LCRH) = UART_LCRH_WLEN_8 | UART_LCRH_FEN;

    /* 4. We poll, so mask (disable) every UART interrupt and clear any pending one. */
    *uart_register(UART_IMSC) = 0;
    *uart_register(UART_ICR) = UART_ICR_ALL;

    /* 5. Turn it back on, with both directions enabled. */
    *uart_register(UART_CR) = UART_CR_UARTEN | UART_CR_TXE | UART_CR_RXE;
}

/* Send one raw byte: wait for room in the transmit FIFO, then write it. */
static void uart_send_byte(char c)
{
    while (*uart_register(UART_FR) & UART_FR_TXFF) {
        /* FIFO full: keep waiting ("busy-waiting") */
    }
    *uart_register(UART_DR) = (uint32_t)(unsigned char)c;
}

void uart_putc(char c)
{
    /* Terminals need "carriage return" (go to column 0) plus "line feed"
     * (go down a line). C strings only contain '\n', so add the '\r' (UART-4). */
    if (c == '\n') {
        uart_send_byte('\r');
    }
    uart_send_byte(c);
}

void uart_puts(const char *s)
{
    while (*s) {
        uart_putc(*s++);
    }
}

int uart_try_getc(void)
{
    if (*uart_register(UART_FR) & UART_FR_RXFE) {
        return -1; /* receive FIFO empty: nothing to read */
    }
    /* The low 8 bits are the byte; the bits above are error flags we ignore. */
    return (int)(*uart_register(UART_DR) & 0xff);
}

int uart_getc(void)
{
    int c;
    while ((c = uart_try_getc()) < 0) {
        /* nothing received yet: keep waiting */
    }
    return c;
}
