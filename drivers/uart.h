/*
 * uart.h — the serial console driver's interface
 *
 * Heniek talks to you through one serial port (a UART). These functions
 * send and receive single bytes; kernel/console.c builds kprintf() on top.
 * The implementation is in drivers/uart.c.
 */
#ifndef DRIVERS_UART_H
#define DRIVERS_UART_H

/* Set up the UART: 115200 baud, 8 data bits, no parity, 1 stop bit ("8N1"). */
void uart_init(void);

/* Send one character. A '\n' is sent as "\r\n" so terminals start a new line properly. */
void uart_putc(char c);

/* Send a whole C string. */
void uart_puts(const char *s);

/* Return a byte if one has already arrived, otherwise -1 without waiting (UART-6). */
int uart_try_getc(void);

/* Has a byte arrived? (It stays there for uart_try_getc.) */
int uart_has_input(void);

#endif /* DRIVERS_UART_H */
