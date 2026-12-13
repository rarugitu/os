/*
 * usb.h — USB devices: finding, setting up and listening to them (PRD 0010)
 *
 * The kernel calls these three in order: usb_find_controller() at boot,
 * before the MMU is on (it reads PCI configuration space and adds the
 * controller's registers to the page tables); usb_init() once the MMU is on;
 * then usb_poll() whenever it waits for input.
 */
#ifndef DRIVERS_USB_H
#define DRIVERS_USB_H

void usb_find_controller(void);
void usb_init(void);
void usb_poll(void);

#endif /* DRIVERS_USB_H */
