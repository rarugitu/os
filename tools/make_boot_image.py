#!/usr/bin/env python3
"""
make_boot_image.py — put BOOTAA64.EFI on a bootable FAT image and ISO

UEFI firmware boots removable media by running \\EFI\\BOOT\\BOOTAA64.EFI from
a FAT file system (UEFI 2.10, section 3.5.1.1). This script builds, using
only the Python standard library (so a Mac needs no extra tools, PRD 0007
HOST-3):

  esp.img     a 1.44 MB FAT12 image ("EFI System Partition") with that file,
  grazie.iso  a CD-ROM image (ISO 9660) whose El Torito boot entry, marked
              "EFI", is esp.img. Parallels' "install from image" wizard and
              QEMU's virtual CD drive both take it as it is.

Usage:
  python3 tools/make_boot_image.py --efi build/parallels/BOOTAA64.EFI \\
      --fat build/parallels/esp.img --iso build/parallels/grazie.iso
"""

import argparse
import struct
import sys
from pathlib import Path

# ---- FAT12: the file system of floppy disks, still understood by every UEFI.
SECTOR = 512
TOTAL_SECTORS = 2880          # a 1.44 MB floppy
RESERVED_SECTORS = 1          # just the boot sector
FAT_COUNT = 2
SECTORS_PER_FAT = 9
ROOT_ENTRIES = 224
ROOT_SECTORS = ROOT_ENTRIES * 32 // SECTOR
FIRST_DATA_SECTOR = RESERVED_SECTORS + FAT_COUNT * SECTORS_PER_FAT + ROOT_SECTORS
DIRECTORY_ATTRIBUTE = 0x10
FILE_ATTRIBUTE = 0x20
END_OF_CHAIN = 0xFFF


def dir_entry(name, attribute, cluster, size):
    """One 32-byte directory entry; name is an 8.3 name such as 'BOOTAA64.EFI'."""
    base, _, extension = name.partition(".")
    short_name = base.ljust(8).encode() + extension.ljust(3).encode()
    return struct.pack("<11sB10xHHHI", short_name, attribute, 0, 0x21, cluster, size)


def build_fat(efi_bytes):
    image = bytearray(TOTAL_SECTORS * SECTOR)
    # The boot sector with the BIOS Parameter Block, which describes the layout.
    struct.pack_into("<3s8sHBHBHHBHHHII", image, 0, b"\xeb\x3c\x90", b"GRAZIE  ", SECTOR, 1,
                     RESERVED_SECTORS, FAT_COUNT, ROOT_ENTRIES, TOTAL_SECTORS, 0xF0,
                     SECTORS_PER_FAT, 18, 2, 0, 0)
    struct.pack_into("<BBBI11s8s", image, 36, 0, 0, 0x29, 0x6772617A, b"GRAZIE     ",
                     b"FAT12   ")
    image[510:512] = b"\x55\xaa"

    # Clusters (one sector each): 2 = \EFI, 3 = \EFI\BOOT, 4... = the file.
    file_clusters = max(1, -(-len(efi_bytes) // SECTOR))
    if 4 + file_clusters > TOTAL_SECTORS - FIRST_DATA_SECTOR:
        sys.exit("error: BOOTAA64.EFI is too big for a 1.44 MB image")
    fat = {0: 0xFF0, 1: END_OF_CHAIN, 2: END_OF_CHAIN, 3: END_OF_CHAIN}
    for i in range(file_clusters):
        cluster = 4 + i
        fat[cluster] = cluster + 1 if i < file_clusters - 1 else END_OF_CHAIN
    table = bytearray(SECTORS_PER_FAT * SECTOR)
    for cluster, value in fat.items():          # FAT12 packs two 12-bit entries in 3 bytes
        offset = cluster * 3 // 2
        if cluster % 2 == 0:
            table[offset] = value & 0xFF
            table[offset + 1] = (table[offset + 1] & 0xF0) | (value >> 8)
        else:
            table[offset] = (table[offset] & 0x0F) | ((value & 0x0F) << 4)
            table[offset + 1] = value >> 4
    for copy in range(FAT_COUNT):
        start = (RESERVED_SECTORS + copy * SECTORS_PER_FAT) * SECTOR
        image[start:start + len(table)] = table

    def cluster_offset(cluster):
        return (FIRST_DATA_SECTOR + cluster - 2) * SECTOR

    root = (RESERVED_SECTORS + FAT_COUNT * SECTORS_PER_FAT) * SECTOR
    image[root:root + 32] = dir_entry("EFI", DIRECTORY_ATTRIBUTE, 2, 0)
    efi_dir = (dir_entry(".", DIRECTORY_ATTRIBUTE, 2, 0) + dir_entry("..", DIRECTORY_ATTRIBUTE, 0, 0)
               + dir_entry("BOOT", DIRECTORY_ATTRIBUTE, 3, 0))
    image[cluster_offset(2):cluster_offset(2) + len(efi_dir)] = efi_dir
    boot_dir = (dir_entry(".", DIRECTORY_ATTRIBUTE, 3, 0) + dir_entry("..", DIRECTORY_ATTRIBUTE, 2, 0)
                + dir_entry("BOOTAA64.EFI", FILE_ATTRIBUTE, 4, len(efi_bytes)))
    image[cluster_offset(3):cluster_offset(3) + len(boot_dir)] = boot_dir
    image[cluster_offset(4):cluster_offset(4) + len(efi_bytes)] = efi_bytes
    return bytes(image)


# ---- ISO 9660 with an El Torito boot catalog: a CD-ROM that boots esp.img.
ISO_SECTOR = 2048
PVD_SECTOR, BOOT_RECORD_SECTOR, TERMINATOR_SECTOR = 16, 17, 18
CATALOG_SECTOR, PATH_TABLE_L, PATH_TABLE_M, ROOT_SECTOR, IMAGE_SECTOR = 19, 20, 21, 22, 23
PLATFORM_EFI = 0xEF


def both_endian_32(value):
    return struct.pack("<I", value) + struct.pack(">I", value)


def both_endian_16(value):
    return struct.pack("<H", value) + struct.pack(">H", value)


def directory_record(name, sector):
    record = struct.pack("<BB", 34, 0) + both_endian_32(sector) + both_endian_32(ISO_SECTOR)
    record += bytes(7) + struct.pack("<BBB", 0x02, 0, 0) + both_endian_16(1)
    return record + struct.pack("<B", 1) + name


def build_iso(fat_bytes):
    total = IMAGE_SECTOR + -(-len(fat_bytes) // ISO_SECTOR)
    iso = bytearray(total * ISO_SECTOR)

    def sector(n):
        return n * ISO_SECTOR

    # Primary Volume Descriptor: the CD's table of contents.
    pvd = bytearray(ISO_SECTOR)
    pvd[0:8] = b"\x01CD001\x01\x00"
    pvd[8:40] = b" " * 32
    pvd[40:72] = b"GRAZIE".ljust(32)
    pvd[80:88] = both_endian_32(total)
    pvd[120:124] = both_endian_16(1)
    pvd[124:128] = both_endian_16(1)
    pvd[128:132] = both_endian_16(ISO_SECTOR)
    pvd[132:140] = both_endian_32(10)
    pvd[140:144] = struct.pack("<I", PATH_TABLE_L)
    pvd[148:152] = struct.pack(">I", PATH_TABLE_M)
    pvd[156:190] = directory_record(b"\x00", ROOT_SECTOR)
    pvd[190:813] = b" " * 623
    for date in (813, 830, 847, 864):
        pvd[date:date + 17] = b"0" * 16 + b"\x00"
    pvd[881] = 1
    iso[sector(PVD_SECTOR):sector(PVD_SECTOR + 1)] = pvd

    # Boot Record: "an El Torito boot catalog is at sector 19".
    boot = bytearray(ISO_SECTOR)
    boot[0:7] = b"\x00CD001\x01"
    boot[7:39] = b"EL TORITO SPECIFICATION".ljust(32, b"\x00")
    boot[71:75] = struct.pack("<I", CATALOG_SECTOR)
    iso[sector(BOOT_RECORD_SECTOR):sector(BOOT_RECORD_SECTOR + 1)] = boot
    iso[sector(TERMINATOR_SECTOR):sector(TERMINATOR_SECTOR) + 7] = b"\xffCD001\x01"

    # Boot catalog: a validation entry (with a checksum), then the boot entry.
    validation = bytearray(struct.pack("<BB2x24sH2s", 1, PLATFORM_EFI, b"Grazie", 0, b"\x55\xaa"))
    checksum = -sum(struct.unpack("<16H", validation)) & 0xFFFF
    struct.pack_into("<H", validation, 28, checksum)
    entry = struct.pack("<BBHBxHI20x", 0x88, 0, 0, 0, min(len(fat_bytes) // SECTOR, 0xFFFF),
                        IMAGE_SECTOR)
    iso[sector(CATALOG_SECTOR):sector(CATALOG_SECTOR) + 64] = validation + entry

    # Path tables (little- and big-endian) and the root directory: just "." and "..".
    iso[sector(PATH_TABLE_L):sector(PATH_TABLE_L) + 10] = struct.pack("<BBIHBx", 1, 0, ROOT_SECTOR, 1, 0)
    iso[sector(PATH_TABLE_M):sector(PATH_TABLE_M) + 10] = struct.pack(">BBIHBx", 1, 0, ROOT_SECTOR, 1, 0)
    root = directory_record(b"\x00", ROOT_SECTOR) + directory_record(b"\x01", ROOT_SECTOR)
    iso[sector(ROOT_SECTOR):sector(ROOT_SECTOR) + len(root)] = root

    iso[sector(IMAGE_SECTOR):sector(IMAGE_SECTOR) + len(fat_bytes)] = fat_bytes
    return bytes(iso)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    parser.add_argument("--efi", required=True, help="the EFI application (BOOTAA64.EFI)")
    parser.add_argument("--fat", required=True, help="where to write the FAT image")
    parser.add_argument("--iso", required=True, help="where to write the ISO image")
    args = parser.parse_args()

    fat = build_fat(Path(args.efi).read_bytes())
    Path(args.fat).write_bytes(fat)
    # Rewrite the ISO in place (same file), so a VM pointing at it sees the new build.
    with open(args.iso, "r+b" if Path(args.iso).exists() else "wb") as out:
        out.write(build_iso(fat))
        out.truncate()
    print(f"wrote {args.fat} and {args.iso}")


if __name__ == "__main__":
    main()
