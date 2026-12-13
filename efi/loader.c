/*
 * loader.c — the EFI loader: from UEFI firmware to Heniek's kernel
 *
 * On QEMU and the Raspberry Pi, something simply copies the kernel to its
 * address and jumps to it. A Parallels VM works like a modern PC instead:
 * its UEFI firmware runs an "EFI application" from a disk, and keeps
 * control of the machine (memory, screen, devices) until the application
 * says it's done. This file is that application. Its job, in order:
 *
 *   1. find the screen (the firmware's Graphics Output Protocol, GOP) and
 *      say hello on the firmware's console (the VM window),
 *   2. check that the UART is where board/<board>.h says (ACPI DBG2 table),
 *   3. ask the firmware for exactly the memory the kernel needs,
 *   4. copy the kernel there (it's embedded in this file: efi/kernel_image.S),
 *      and write down what the kernel needs to know (the screen, PCIe) in a
 *      boot info record just below it (efi/boot_info.h),
 *   5. tell the firmware to step aside (ExitBootServices),
 *   6. switch the MMU and caches off and jump (efi/handoff.S).
 *
 * After step 5 the firmware is gone: no more printing on the VM window,
 * no more memory allocation. That's why everything that can fail happens
 * before it, with a clear message.
 *
 * Built with LOADER_DEBUG=1, it also runs efi/probe.c first, which lists
 * what the firmware and the machine offer (ACPI tables, screen modes, PCI
 * and USB devices), on the VM window and on the serial port.
 *
 * Read next: efi/handoff.S, then cpu/boot.S, where the kernel starts.
 * Reference: UEFI Specification 2.10, sections 7.2 (memory) and 7.4 (ExitBootServices).
 */
#include <stdarg.h>
#include <stdint.h>

#include "efi/boot_info.h"
#include "efi/efi.h"
#include "efi/loader.h"
#include "board/board.h"
#include "lib/printf.h"
#include "lib/string.h"

/* Passed in by the Makefile: the kernel's and the shell's addresses. The
 * memory we claim starts one page lower, with the boot info record. */
#define USER_MEMORY_SIZE  (2UL * 1024 * 1024)
#define BOOT_INFO_ADDRESS (KERNEL_BASE_ADDRESS - BOOT_INFO_BELOW_KERNEL)
#define MEMORY_START      BOOT_INFO_ADDRESS
#define MEMORY_END        (USER_BASE_ADDRESS + USER_MEMORY_SIZE)

/* The largest screen mode we switch to (PAR-1): the kernel's text grid
 * covers up to 1920x1080 (drivers/screen.c). */
#define LARGEST_WIDTH  1920
#define LARGEST_HEIGHT 1080

/* ACPI: the GUID under which UEFI publishes the ACPI 2.0+ tables, written
 * as the bytes appear in memory (8868e871-e4f1-11d3-bc22-0080c73c8881). */
static const uint8_t acpi_20_guid[16] = {0x71, 0xe8, 0x68, 0x88, 0xf1, 0xe4, 0xd3, 0x11,
                                         0xbc, 0x22, 0x00, 0x80, 0xc7, 0x3c, 0x88, 0x81};
#define RSDP_XSDT_ADDRESS     24  /* RSDP: where the 64-bit table list (XSDT) is */
#define DBG2_DEVICE_OFFSET    36  /* DBG2: offset of the first debug-device entry */
#define DBG2_DEVICE_COUNT     40  /* DBG2: number of entries */
#define DEVICE_LENGTH         1   /* entry: its own length */
#define DEVICE_PORT_TYPE      12  /* entry: what kind of port */
#define DEVICE_ADDRESS_OFFSET 18  /* entry: where its address structure is */
#define ADDRESS_FIELD         4   /* address structure: where the 64-bit address is */
#define PORT_TYPE_SERIAL      0x8000

/* GOP's GUID, as bytes in memory (9042a9de-23dc-4a38-96fb-7aded080516a). */
const uint8_t gop_guid[16] = {0xde, 0xa9, 0x42, 0x90, 0xdc, 0x23, 0x38, 0x4a,
                              0x96, 0xfb, 0x7a, 0xde, 0xd0, 0x80, 0x51, 0x6a};

#define MEMORY_MAP_BYTES  (32 * 1024)
#define EXIT_ATTEMPTS     3       /* tries at ExitBootServices (see step 5) */
#define CONVENTIONAL_MEMORY 7     /* memory-map type of free RAM */

/* From efi/kernel_image.S, efi/header.S and efi/efi.ld. */
extern const char kernel_image_start[], kernel_image_end[];
/* Linked at address 0 and reached PC-relatively, so these give the
 * run-time start and end of the loader in memory, wherever UEFI put it. */
extern char efi_image_start[], __efi_image_end[];

/* From efi/handoff.S. */
void efi_clean_to_memory(uint64_t start, uint64_t end);
__attribute__((noreturn)) void efi_handoff(uint64_t entry, uint64_t start, uint64_t end,
                                           uint64_t boot_info);

struct efi_system_table *system_table;
static uint8_t memory_map[MEMORY_MAP_BYTES];
static struct boot_info info; /* filled in here, copied below the kernel in step 4 */

/* Debug builds can also echo everything they print to the serial port, so
 * the probe's report can be copied from `make parallels`. Only on boards
 * that ask for it (where the firmware console is a screen, not the serial
 * port), and only once the firmware's DBG2 table has confirmed the UART's
 * address: writing to a wrong address could hit some other device. */
#if defined(LOADER_DEBUG) && defined(BOARD_LOADER_ECHO_SERIAL)
#define PL011_DATA       0x00     /* PL011 register: send a character */
#define PL011_FLAGS      0x18     /* PL011 register: status flags */
#define PL011_FLAGS_TXFF (1 << 5) /* "transmit buffer full" */
static int echo_to_serial;

static void serial_echo(char c)
{
    volatile uint32_t *uart = (volatile uint32_t *)BOARD_UART_BASE;
    if (!echo_to_serial) {
        return;
    }
    if (c == '\n') {
        serial_echo('\r');
    }
    while (uart[PL011_FLAGS / 4] & PL011_FLAGS_TXFF) {
    }
    uart[PL011_DATA / 4] = (uint32_t)c;
}
#else
static void serial_echo(char c)
{
    (void)c;
}
#endif

/* ---- Printing on the firmware console ------------------------------------
 * UEFI wants UTF-16 text with "\r\n" line endings. We reuse lib/printf.c's
 * formatter and convert each character, flushing a small buffer at a time. */
struct console_buffer {
    efi_char16 text[64];
    int length;
};

static void flush(struct console_buffer *buffer)
{
    buffer->text[buffer->length] = 0;
    system_table->console_out->output_string(system_table->console_out, buffer->text);
    buffer->length = 0;
}

static void put_char16(char c, void *context)
{
    struct console_buffer *buffer = context;
    if (c != '\r') {
        serial_echo(c);
    }
    if (c == '\n') {
        put_char16('\r', context);
    }
    buffer->text[buffer->length++] = (efi_char16)c;
    if (buffer->length == 62) {
        flush(buffer);
    }
}

void print(const char *format, ...)
{
    struct console_buffer buffer = {.length = 0};
    va_list args;
    va_start(args, format);
    format_output(put_char16, &buffer, format, args);
    va_end(args);
    flush(&buffer);
}

/* ---- Reading ACPI tables (helpers in efi/loader.h) ------------------------ */

/* The XSDT: the list of all ACPI tables. UEFI publishes where it is in its
 * "configuration table", under the ACPI 2.0 GUID. */
const uint8_t *find_xsdt(void)
{
    for (uint64_t i = 0; i < system_table->number_of_table_entries; i++) {
        struct efi_configuration_table *entry = &system_table->configuration_table[i];
        if (memcmp(entry->vendor_guid, acpi_20_guid, sizeof(acpi_20_guid)) == 0) {
            const uint8_t *rsdp = entry->vendor_table;
            return (const uint8_t *)read_u64(rsdp + RSDP_XSDT_ADDRESS);
        }
    }
    return 0;
}

/* Find the ACPI table with this 4-letter signature, or return 0. The XSDT
 * is a header followed by 8-byte addresses, one per table. */
const uint8_t *find_acpi_table(const char *signature)
{
    const uint8_t *xsdt = find_xsdt();
    if (!xsdt) {
        return 0;
    }
    uint32_t length = read_u32(xsdt + ACPI_LENGTH);
    for (uint32_t offset = ACPI_HEADER_SIZE; offset + 8 <= length; offset += 8) {
        const uint8_t *table = (const uint8_t *)read_u64(xsdt + offset);
        if (memcmp(table, signature, 4) == 0) {
            return table;
        }
    }
    return 0;
}

/* The address of the first serial port in the DBG2 table, or 0 if there's none. */
static uint64_t dbg2_serial_address(void)
{
    const uint8_t *dbg2 = find_acpi_table("DBG2");
    if (!dbg2) {
        return 0;
    }
    const uint8_t *device = dbg2 + read_u32(dbg2 + DBG2_DEVICE_OFFSET);
    for (uint32_t i = 0; i < read_u32(dbg2 + DBG2_DEVICE_COUNT); i++) {
        if (read_u16(device + DEVICE_PORT_TYPE) == PORT_TYPE_SERIAL) {
            const uint8_t *address = device + read_u16(device + DEVICE_ADDRESS_OFFSET);
            return read_u64(address + ADDRESS_FIELD);
        }
        device += read_u16(device + DEVICE_LENGTH);
    }
    return 0;
}

/* ---- The screen (PAR-1, PAR-5) ------------------------------------------------ */

/* Can the kernel draw in this mode? Only with 32-bit pixels in one of the two
 * byte orders it knows, not "bit masks" or "BLT only" (no framebuffer at all). */
static int usable(const struct efi_gop_mode_info *mode)
{
    return mode->pixel_format == EFI_PIXEL_RGBX || mode->pixel_format == EFI_PIXEL_BGRX;
}

/* Find the screen, switch to the biggest usable mode up to 1920x1080 if it's
 * bigger than the current one, and note the framebuffer in the boot info.
 * Switching modes clears the screen, so this runs before we print anything. */
static void find_screen(void)
{
    struct efi_gop *gop = 0;
    if (system_table->boot_services->locate_protocol(gop_guid, 0, (void **)&gop) != EFI_SUCCESS ||
        !gop) {
        return; /* no screen: info.pixel_format stays BOOT_INFO_PIXELS_NONE */
    }
    uint32_t best = gop->current->mode;
    uint64_t best_pixels = (uint64_t)gop->current->info->width * gop->current->info->height;
    for (uint32_t number = 0; number < gop->current->max_mode; number++) {
        uint64_t size;
        struct efi_gop_mode_info *mode;
        if (gop->query_mode(gop, number, &size, &mode) == EFI_SUCCESS && usable(mode) &&
            mode->width <= LARGEST_WIDTH && mode->height <= LARGEST_HEIGHT &&
            (uint64_t)mode->width * mode->height > best_pixels) {
            best = number;
            best_pixels = (uint64_t)mode->width * mode->height;
        }
    }
    if (best != gop->current->mode) {
        gop->set_mode(gop, best); /* if it fails, the current mode stays: fine too */
    }

    struct efi_gop_mode *current = gop->current;
    if (!usable(current->info)) {
        return;
    }
    info.pixel_format = current->info->pixel_format == EFI_PIXEL_RGBX ? BOOT_INFO_PIXELS_RGBX
                                                                      : BOOT_INFO_PIXELS_BGRX;
    info.framebuffer = current->framebuffer_base;
    info.framebuffer_size = current->framebuffer_size;
    info.width = current->info->width;
    info.height = current->info->height;
    info.pixels_per_line = current->info->pixels_per_line;
}

/* Where PCIe's configuration space is (the first MCFG entry), for the USB
 * driver (PRD 0010 PCI-5). No MCFG table: pcie_ecam stays 0. */
static void find_pcie(void)
{
    const uint8_t *mcfg = find_acpi_table("MCFG");
    if (mcfg && read_u32(mcfg + ACPI_LENGTH) >= MCFG_FIRST_ENTRY + MCFG_ENTRY_SIZE) {
        info.pcie_ecam = read_u64(mcfg + MCFG_FIRST_ENTRY);
        info.pcie_first_bus = mcfg[MCFG_FIRST_ENTRY + MCFG_START_BUS];
        info.pcie_last_bus = mcfg[MCFG_FIRST_ENTRY + MCFG_END_BUS];
    }
}

/* Where the GIC is (PRD 0011 GIC-3): the MADT's GIC entries. Only the first
 * CPU interface counts: that's core 0's, the one Heniek runs on. */
static void find_gic(void)
{
    const uint8_t *madt = find_acpi_table("APIC");
    if (!madt) {
        return;
    }
    uint32_t length = read_u32(madt + ACPI_LENGTH);
    uint64_t own_gicr = 0; /* core 0's redistributor, from its GICC entry */
    for (uint32_t at = MADT_FIRST_ENTRY; at + 2 <= length && madt[at + 1] >= 2; at += madt[at + 1]) {
        const uint8_t *entry = madt + at;
        if (entry[0] == MADT_GICD) {
            info.gicd = read_u64(entry + GICD_BASE);
            info.gic_version = entry[GICD_VERSION];
        } else if (entry[0] == MADT_GICR && !info.gicr) {
            info.gicr = read_u64(entry + GICR_BASE);
        } else if (entry[0] == MADT_GICC && !info.gicc) {
            info.gicc = read_u64(entry + GICC_BASE);
            own_gicr = read_u64(entry + GICC_GICR_BASE);
        }
    }
    if (!info.gicr) {
        info.gicr = own_gicr; /* no redistributor range: use the one in GICC */
    }
}

/* ---- The memory map --------------------------------------------------------- */
static efi_status get_memory_map(uint64_t *map_key, uint64_t *map_size,
                                 uint64_t *descriptor_size)
{
    uint32_t descriptor_version;
    *map_size = sizeof(memory_map);
    return system_table->boot_services->get_memory_map(
        map_size, (struct efi_memory_descriptor *)memory_map, map_key, descriptor_size,
        &descriptor_version);
}

/* Print the free RAM ranges: what to look at if the kernel's memory isn't free. */
static void print_free_memory(void)
{
    uint64_t key, size, step;
    if (get_memory_map(&key, &size, &step) != EFI_SUCCESS) {
        return;
    }
    print("Free memory ranges:\n");
    for (uint64_t offset = 0; offset < size; offset += step) {
        struct efi_memory_descriptor *d = (void *)(memory_map + offset);
        if (d->type == CONVENTIONAL_MEMORY) {
            print("  %lx - %lx\n", d->physical_start,
                  d->physical_start + d->number_of_pages * EFI_PAGE_SIZE);
        }
    }
}

/* ---- The entry point: the firmware calls this ---------------------------- */
efi_status efi_main(efi_handle image, struct efi_system_table *table)
{
    system_table = table;

    /* 1. The screen first: changing its mode would wipe what we print. */
    find_screen();
    print("\nHeniek EFI loader: starting Heniek.\n");
    if (info.pixel_format != BOOT_INFO_PIXELS_NONE) {
        print("Its console: the serial port, and this screen (%ux%u) once it starts.\n",
              info.width, info.height);
    } else {
        print("No usable screen (GOP): Heniek's console is the serial port only.\n");
    }

    /* 2. Is the UART where the board header says? Fail loudly if not. */
    uint64_t uart = dbg2_serial_address();
#ifdef LOADER_DEBUG
#ifdef BOARD_LOADER_ECHO_SERIAL
    echo_to_serial = (uart == BOARD_UART_BASE);
#endif
    probe_machine(); /* before anything can stop us: the report is most useful then */
#endif
    if (uart && uart != BOARD_UART_BASE) {
        print("ERROR: the firmware says the UART is at %lx, but %s says %lx.\n", uart,
              BOARD_HEADER, BOARD_UART_BASE);
        return EFI_UNSUPPORTED;
    }

    /* 3. Claim the kernel's and the shell's memory, at their fixed addresses. */
    uint64_t address = MEMORY_START;
    uint64_t pages = (MEMORY_END - MEMORY_START) / EFI_PAGE_SIZE;
    efi_status status = system_table->boot_services->allocate_pages(
        EFI_ALLOCATE_ADDRESS, EFI_LOADER_DATA, pages, &address);
    if (status != EFI_SUCCESS) {
        print("ERROR: memory %lx - %lx isn't free (status %lx).\n", MEMORY_START, MEMORY_END,
              status);
        print_free_memory();
        return status;
    }
#ifdef LOADER_DEBUG
    print_free_memory();
#endif

    /* 4. Copy the kernel to its address, and the boot info record below it. */
    uint64_t kernel_size = (uint64_t)(kernel_image_end - kernel_image_start);
    memcpy((void *)KERNEL_BASE_ADDRESS, kernel_image_start, kernel_size);
    find_pcie();
    find_gic();
    memcpy(info.magic, BOOT_INFO_MAGIC, BOOT_INFO_MAGIC_LENGTH);
    info.version = BOOT_INFO_VERSION;
    memcpy((void *)BOOT_INFO_ADDRESS, &info, sizeof(info));
    print("Kernel copied to %lx (%lu bytes). Handing over.\n", KERNEL_BASE_ADDRESS,
          kernel_size);

    /* 5. Say goodbye to the firmware. ExitBootServices needs the "key" of
     * the latest memory map. If anything changed the map in between, the
     * call fails, and the specification says: get the map again and retry.
     * No printing in between: that could change the map again. */
    uint64_t key, size, step;
    for (int attempt = 0; attempt < EXIT_ATTEMPTS; attempt++) {
        status = get_memory_map(&key, &size, &step);
        if (status == EFI_SUCCESS) {
            status = system_table->boot_services->exit_boot_services(image, key);
        }
        if (status == EFI_SUCCESS || status == EFI_BUFFER_TOO_SMALL) {
            break;
        }
    }
    if (status != EFI_SUCCESS) {
        print("ERROR: ExitBootServices failed (status %lx).\n", status);
        return EFI_LOAD_ERROR;
    }

    /* 6. The firmware is gone. Make our own code safe to run with the caches
     * off, then switch them off and jump (efi/handoff.S). */
    efi_clean_to_memory((uint64_t)efi_image_start, (uint64_t)__efi_image_end);
    efi_handoff(KERNEL_BASE_ADDRESS, MEMORY_START, MEMORY_END, BOOT_INFO_ADDRESS);
}
