/*
 * efi.h — the few pieces of UEFI that the loader uses
 *
 * UEFI firmware hands an EFI application one big structure, the "system
 * table", full of pointers to function tables. Real projects include the
 * thousands of lines of EDK2 or gnu-efi headers for this. We only need a
 * handful of entries, so we spell out just those, in exactly the order the
 * UEFI specification lists them. Unused entries are plain `void *` slots
 * that keep the later ones at the right offset.
 *
 * On AArch64, UEFI functions use the normal C calling convention, so these
 * function pointers can be called like any C function.
 *
 * Reference: UEFI Specification 2.10, chapters 4 (system table) and 7 (boot services).
 */
#ifndef EFI_EFI_H
#define EFI_EFI_H

#include <stdint.h>

typedef uint64_t efi_status;   /* 0 = success; errors have the top bit set */
typedef void *efi_handle;      /* an opaque "thing" the firmware knows about */
typedef uint16_t efi_char16;   /* UEFI text is UTF-16 */

#define EFI_SUCCESS          0
#define EFI_ERROR_BIT        (1UL << 63)
#define EFI_LOAD_ERROR       (EFI_ERROR_BIT | 1)
#define EFI_UNSUPPORTED      (EFI_ERROR_BIT | 3)
#define EFI_BUFFER_TOO_SMALL (EFI_ERROR_BIT | 5)

/* AllocatePages: "give me exactly this address" (not "anywhere"). */
#define EFI_ALLOCATE_ADDRESS 2
/* The memory type we claim: "data belonging to a loaded program". */
#define EFI_LOADER_DATA      2
#define EFI_PAGE_SIZE        4096

/* Every UEFI table starts with this header. */
struct efi_table_header {
    uint64_t signature;
    uint32_t revision;
    uint32_t header_size;
    uint32_t crc32;
    uint32_t reserved;
};

/* The text console (on Parallels: the VM window; on QEMU: the serial port). */
struct efi_text_output {
    void *reset;
    efi_status (*output_string)(struct efi_text_output *self, const efi_char16 *text);
};

/* One entry of the memory map: a range of physical memory and what it's used for. */
struct efi_memory_descriptor {
    uint32_t type;           /* 7 = free ("conventional") memory */
    uint32_t padding;
    uint64_t physical_start;
    uint64_t virtual_start;
    uint64_t number_of_pages;
    uint64_t attributes;
};

/* Boot services: what the firmware offers until ExitBootServices(). */
struct efi_boot_services {
    struct efi_table_header header;
    void *raise_tpl;
    void *restore_tpl;
    efi_status (*allocate_pages)(uint32_t type, uint32_t memory_type, uint64_t pages,
                                 uint64_t *address);
    void *free_pages;
    efi_status (*get_memory_map)(uint64_t *map_size, struct efi_memory_descriptor *map,
                                 uint64_t *map_key, uint64_t *descriptor_size,
                                 uint32_t *descriptor_version);
    void *unused[21]; /* allocate_pool ... unload_image: 21 services we don't use */
    efi_status (*exit_boot_services)(efi_handle image, uint64_t map_key);
    void *unused2[10]; /* get_next_monotonic_count ... locate_handle_buffer */
    /* "Find me any implementation of the protocol with this GUID." */
    efi_status (*locate_protocol)(const uint8_t *guid, void *registration, void **interface);
};

/* ---- The Graphics Output Protocol (GOP): the firmware's screen ------------
 * UEFI describes the screen as a framebuffer (one 32-bit value per pixel)
 * plus a list of "modes" (resolutions). Reference: UEFI 2.10, section 12.9. */

/* How the 4 bytes of a pixel are laid out. */
#define EFI_PIXEL_RGBX      0 /* red, green, blue, unused: 8 bits each */
#define EFI_PIXEL_BGRX      1 /* blue, green, red, unused */
#define EFI_PIXEL_BIT_MASK  2 /* described by four masks (pixel_masks) */
#define EFI_PIXEL_BLT_ONLY  3 /* no framebuffer: drawing only through the firmware */

struct efi_gop_mode_info {
    uint32_t version;
    uint32_t width;           /* visible pixels per line */
    uint32_t height;          /* visible lines */
    uint32_t pixel_format;    /* EFI_PIXEL_... */
    uint32_t pixel_masks[4];  /* red, green, blue, reserved (EFI_PIXEL_BIT_MASK only) */
    uint32_t pixels_per_line; /* the framebuffer's stride: can be more than width */
};

struct efi_gop_mode {
    uint32_t max_mode;               /* modes are numbered 0 .. max_mode - 1 */
    uint32_t mode;                   /* the current one */
    struct efi_gop_mode_info *info;  /* details of the current one */
    uint64_t info_size;
    uint64_t framebuffer_base;       /* physical address of pixel (0, 0) */
    uint64_t framebuffer_size;       /* in bytes */
};

struct efi_gop {
    efi_status (*query_mode)(struct efi_gop *self, uint32_t mode, uint64_t *info_size,
                             struct efi_gop_mode_info **info);
    efi_status (*set_mode)(struct efi_gop *self, uint32_t mode);
    void *blt;
    struct efi_gop_mode *current;
};

/* An entry of the "configuration table": a GUID naming a table, and where it is. */
struct efi_configuration_table {
    uint8_t vendor_guid[16];
    void *vendor_table;
};

/* The system table: the loader's starting point. */
struct efi_system_table {
    struct efi_table_header header;
    efi_char16 *firmware_vendor;
    uint32_t firmware_revision;
    efi_handle console_in_handle;
    void *console_in;
    efi_handle console_out_handle;
    struct efi_text_output *console_out;
    efi_handle standard_error_handle;
    struct efi_text_output *standard_error;
    void *runtime_services;
    struct efi_boot_services *boot_services;
    uint64_t number_of_table_entries;
    struct efi_configuration_table *configuration_table;
};

#endif /* EFI_EFI_H */
