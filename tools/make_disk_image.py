#!/usr/bin/env python3
"""
make_disk_image.py — turn a folder of boot files into a ready-to-write disk image

A Raspberry Pi 4 boots from a USB stick (or an SD card) by finding the first
FAT partition on it and reading start4.elf, config.txt, kernel8.img and so on
from there. This script builds that whole disk as one file, so balenaEtcher,
Raspberry Pi Imager or `dd` can write it in one step (PRD 0008):

  sector 0           the MBR: a partition table with one bootable FAT32 partition
  1 MiB onwards      the FAT32 file system "HENIEK", holding every file in --from

It uses only the Python standard library (no mkfs, no hdiutil), so it runs the
same on a Mac and in CI, and the same input always gives the same bytes
(fixed dates and volume ID, sorted file names), which makes builds reproducible.

Usage:
  python3 tools/make_disk_image.py --from build/rpi4/boot --out build/rpi4/heniek.img --zip
"""

import argparse
import struct
import sys
import zipfile
from pathlib import Path

SECTOR = 512
IMAGE_SECTORS = 64 * 1024 * 1024 // SECTOR       # a 64 MiB disk (PRD 0008 T1)
PARTITION_START = 1024 * 1024 // SECTOR          # the partition starts at 1 MiB
PARTITION_SECTORS = IMAGE_SECTORS - PARTITION_START
PARTITION_TYPE_FAT32_LBA = 0x0C

# ---- FAT32 layout (PRD 0008 T1): one 512-byte sector per cluster.
RESERVED_SECTORS = 32          # boot sector (0), FSInfo (1), backup boot sector (6)
FSINFO_SECTOR = 1
BACKUP_BOOT_SECTOR = 6
FAT_COUNT = 2
ROOT_CLUSTER = 2
MEDIA_FIXED_DISK = 0xF8
END_OF_CHAIN = 0x0FFFFFFF
VOLUME_ID = 0x48454E49         # "HENI": fixed, so every build is identical
VOLUME_LABEL = b"HENIEK     "

# Sectors per FAT: each cluster needs a 4-byte FAT entry, and the FATs themselves
# take room from the clusters. This is the formula from Microsoft's FAT spec.
SECTORS_PER_FAT = -(-(PARTITION_SECTORS - RESERVED_SECTORS) // ((256 * 1 + FAT_COUNT) // 2))
FIRST_DATA_SECTOR = RESERVED_SECTORS + FAT_COUNT * SECTORS_PER_FAT
CLUSTER_COUNT = PARTITION_SECTORS - FIRST_DATA_SECTOR
assert CLUSTER_COUNT >= 65525, "too few clusters: tools would call this FAT16, not FAT32"

# Directory entry details.
ATTRIBUTE_VOLUME_LABEL = 0x08
ATTRIBUTE_DIRECTORY = 0x10
ATTRIBUTE_FILE = 0x20
ATTRIBUTE_LONG_NAME = 0x0F
FIXED_DATE = ((2026 - 1980) << 9) | (1 << 5) | 1  # 2026-01-01, in FAT's packed format
SHORT_NAME_CHARACTERS = set("ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!#$%&'()-@^_`{}~")


class FatWriter:
    """Builds a FAT32 file system in memory, one file or directory at a time."""

    def __init__(self):
        self.volume = bytearray(PARTITION_SECTORS * SECTOR)
        self.fat = [0x0FFFFFF8, END_OF_CHAIN]   # entries 0 and 1 are reserved
        self.next_cluster = ROOT_CLUSTER

    def allocate(self, data):
        """Store data in a chain of free clusters; return the first cluster (0 if empty)."""
        if not data:
            return 0
        count = -(-len(data) // SECTOR)
        first = self.next_cluster
        if first + count > CLUSTER_COUNT + 2:
            sys.exit("error: the files don't fit in the image")
        for i in range(count):
            self.fat.append(first + i + 1 if i < count - 1 else END_OF_CHAIN)
        offset = (FIRST_DATA_SECTOR + first - 2) * SECTOR
        self.volume[offset:offset + len(data)] = data
        self.next_cluster += count
        return first

    def add_directory(self, folder, cluster_of_parent):
        """Store a folder and everything in it; return the folder's first cluster."""
        # A directory's own cluster number goes into its "." entry, so reserve the
        # cluster first: compute how many entries it has, then fill them in.
        children = sorted(folder.iterdir(), key=lambda path: path.name)
        entry_count = 2 + sum(1 + long_name_entry_count(child.name) for child in children)
        first = self.allocate(bytes(entry_count * 32))
        names = ShortNames()
        entries = []
        if cluster_of_parent is None:            # the root: a volume label, no "." or ".."
            entries.append(short_entry(VOLUME_LABEL, ATTRIBUTE_VOLUME_LABEL, 0, 0))
        else:
            entries.append(short_entry(b".".ljust(11), ATTRIBUTE_DIRECTORY, first, 0))
            # ".." of a folder in the root points at cluster 0, by convention.
            parent = 0 if cluster_of_parent == ROOT_CLUSTER else cluster_of_parent
            entries.append(short_entry(b"..".ljust(11), ATTRIBUTE_DIRECTORY, parent, 0))
        for child in children:
            short_name = names.take(child.name)
            if child.is_dir():
                cluster = self.add_directory(child, first)
                attribute, size = ATTRIBUTE_DIRECTORY, 0
            else:
                data = child.read_bytes()
                cluster = self.allocate(data)
                attribute, size = ATTRIBUTE_FILE, len(data)
            entries += long_name_entries(child.name, short_name)
            entries.append(short_entry(short_name, attribute, cluster, size))
        table = b"".join(entries)
        offset = (FIRST_DATA_SECTOR + first - 2) * SECTOR
        self.volume[offset:offset + len(table)] = table
        return first

    def finish(self):
        """Write the boot sector, FSInfo and both FATs; return the finished volume."""
        boot = bytearray(SECTOR)
        # Jump instruction, OEM name, then the BIOS Parameter Block (the layout).
        struct.pack_into("<3s8sHBHBHHBHHHII", boot, 0, b"\xeb\x58\x90", b"HENIEK  ", SECTOR, 1,
                         RESERVED_SECTORS, FAT_COUNT, 0, 0, MEDIA_FIXED_DISK, 0, 63, 255,
                         PARTITION_START, PARTITION_SECTORS)
        # The FAT32 part: FAT size, root cluster, where FSInfo and the backup are.
        struct.pack_into("<IHHIHH12xBxBI11s8s", boot, 36, SECTORS_PER_FAT, 0, 0, ROOT_CLUSTER,
                         FSINFO_SECTOR, BACKUP_BOOT_SECTOR, 0x80, 0x29, VOLUME_ID,
                         VOLUME_LABEL, b"FAT32   ")
        boot[510:512] = b"\x55\xaa"
        self.volume[0:SECTOR] = boot
        self.volume[BACKUP_BOOT_SECTOR * SECTOR:(BACKUP_BOOT_SECTOR + 1) * SECTOR] = boot

        # FSInfo: a hint for the OS about free space, so it needn't count.
        free = CLUSTER_COUNT + 2 - self.next_cluster
        fsinfo = bytearray(SECTOR)
        struct.pack_into("<I", fsinfo, 0, 0x41615252)
        struct.pack_into("<IIII", fsinfo, 484, 0x61417272, free, self.next_cluster, 0)
        struct.pack_into("<I", fsinfo, 508, 0xAA550000)
        self.volume[FSINFO_SECTOR * SECTOR:(FSINFO_SECTOR + 1) * SECTOR] = fsinfo

        table = struct.pack(f"<{len(self.fat)}I", *self.fat)
        for copy in range(FAT_COUNT):
            start = (RESERVED_SECTORS + copy * SECTORS_PER_FAT) * SECTOR
            self.volume[start:start + len(table)] = table
        return self.volume


class ShortNames:
    """Gives each file in one folder a unique 8.3 name, e.g. BCM271~1.DTB."""

    def __init__(self):
        self.used = set()

    def take(self, name):
        short = self._make(name, self.used)
        self.used.add(short)
        return short

    @staticmethod
    def _make(name, used):
        base, dot, extension = name.upper().rpartition(".")
        if not dot:
            base, extension = extension, ""
        clean_base = "".join(c for c in base if c in SHORT_NAME_CHARACTERS)
        clean_extension = "".join(c for c in extension if c in SHORT_NAME_CHARACTERS)[:3]
        if len(clean_base) <= 8 and clean_base == base and clean_extension == extension:
            short = clean_base.ljust(8) + clean_extension.ljust(3)
            if short not in used:
                return short.encode()
        for number in range(1, 10):               # NAME~1, NAME~2, ...
            short = (clean_base[:6] + f"~{number}").ljust(8) + clean_extension.ljust(3)
            if short.encode() not in used:
                return short.encode()
        sys.exit(f"error: too many similar names in one folder ({name})")


def short_entry(short_name, attribute, cluster, size):
    """A classic 32-byte entry: 8.3 name, attributes, dates, first cluster, size."""
    return struct.pack("<11sBBBHHHHHHHI", short_name, attribute, 0, 0, 0, FIXED_DATE,
                       FIXED_DATE, cluster >> 16, 0, FIXED_DATE, cluster & 0xFFFF, size)


def long_name_entry_count(name):
    return -(-len(name.encode("utf-16-le")) // 2 // 13)


def long_name_entries(name, short_name):
    """VFAT long-name entries (13 UTF-16 characters each), stored last part first."""
    checksum = 0
    for byte in short_name:                       # ties the long name to its short entry
        checksum = (((checksum & 1) << 7) + (checksum >> 1) + byte) & 0xFF
    characters = list(name.encode("utf-16-le"))
    units = [characters[i] | characters[i + 1] << 8 for i in range(0, len(characters), 2)]
    if len(units) % 13:                           # an end marker, unless exactly full,
        units.append(0x0000)
    while len(units) % 13:                        # then padding
        units.append(0xFFFF)
    pieces = [units[i:i + 13] for i in range(0, len(units), 13)]
    entries = []
    for number, piece in enumerate(pieces, start=1):
        order = number | (0x40 if number == len(pieces) else 0)
        entries.append(struct.pack("<B5HBBB6HH2H", order, *piece[0:5], ATTRIBUTE_LONG_NAME, 0,
                                   checksum, *piece[5:11], 0, *piece[11:13]))
    return list(reversed(entries))


def lba_to_chs(lba):
    """Old cylinder/head/sector form of a sector number (255 heads, 63 sectors per track)."""
    cylinder, rest = divmod(lba, 255 * 63)
    head, sector = divmod(rest, 63)
    if cylinder > 1023:
        return b"\xfe\xff\xff"
    return bytes([head, (sector + 1) | ((cylinder >> 2) & 0xC0), cylinder & 0xFF])


def build_disk(folder):
    fat = FatWriter()
    fat.add_directory(folder, None)
    volume = fat.finish()

    disk = bytearray(IMAGE_SECTORS * SECTOR)
    # The MBR: no boot code (the Pi doesn't need any), a disk signature, and one
    # partition entry: bootable, type FAT32 with LBA addressing, start and size.
    struct.pack_into("<I", disk, 440, VOLUME_ID)
    entry = (bytes([0x80]) + lba_to_chs(PARTITION_START) + bytes([PARTITION_TYPE_FAT32_LBA])
             + lba_to_chs(IMAGE_SECTORS - 1) + struct.pack("<II", PARTITION_START, PARTITION_SECTORS))
    disk[446:462] = entry
    disk[510:512] = b"\x55\xaa"
    disk[PARTITION_START * SECTOR:] = volume
    return bytes(disk)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    parser.add_argument("--from", dest="folder", required=True, help="folder with the boot files")
    parser.add_argument("--out", required=True, help="where to write the disk image (.img)")
    parser.add_argument("--zip", action="store_true", help="also write <out>.zip")
    args = parser.parse_args()

    folder = Path(args.folder)
    if not folder.is_dir():
        sys.exit(f"error: {folder} is not a folder")
    disk = build_disk(folder)
    out = Path(args.out)
    out.write_bytes(disk)
    print(f"wrote {out} ({len(disk) // (1024 * 1024)} MiB)")
    if args.zip:
        # Fixed date and attributes, so the zip is reproducible too (IMG-5).
        info = zipfile.ZipInfo(out.name, date_time=(2026, 1, 1, 0, 0, 0))
        info.compress_type = zipfile.ZIP_DEFLATED
        info.external_attr = 0o644 << 16
        with zipfile.ZipFile(f"{out}.zip", "w") as archive:
            archive.writestr(info, disk, compresslevel=9)
        print(f"wrote {out}.zip ({Path(f'{out}.zip').stat().st_size // 1024} KiB)")


if __name__ == "__main__":
    main()
