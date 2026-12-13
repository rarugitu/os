"""
test_write_image.py — the safety checks of tools/write_image.py (PRD 0008 TST-14)

`make usb` erases a disk, so its checks matter more than most code here.
These tests feed the checks what macOS (`diskutil info -plist`) and Linux
(`lsblk -J -b`) report for a few typical disks, recorded and trimmed to the
fields the checks read, and make sure each disk is accepted or refused as it
should be. Nothing is written anywhere.

Run with: python3 -m unittest discover -s tests   (part of `make test`)
"""

import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "tools"))
import write_image  # noqa: E402  (the path must be set up first)

# macOS: a 32 GB USB stick, the Mac's internal SSD, an APFS container on it,
# a partition of the stick, and a 1 TB external hard disk.
MAC_STICK = {"DeviceIdentifier": "disk4", "WholeDisk": True, "Internal": False,
             "Removable": True, "Ejectable": True, "RemovableMediaOrExternalDevice": True,
             "VirtualOrPhysical": "Physical", "TotalSize": 32_017_047_552,
             "MediaName": "SanDisk Ultra"}
MAC_INTERNAL = {"DeviceIdentifier": "disk0", "WholeDisk": True, "Internal": True,
                "Removable": False, "Ejectable": False, "RemovableMediaOrExternalDevice": False,
                "VirtualOrPhysical": "Physical", "TotalSize": 994_662_584_320}
MAC_CONTAINER = {"DeviceIdentifier": "disk3", "WholeDisk": True, "Internal": True,
                 "Removable": False, "Ejectable": False, "VirtualOrPhysical": "Virtual",
                 "TotalSize": 994_662_584_320}
MAC_PARTITION = dict(MAC_STICK, DeviceIdentifier="disk4s1", WholeDisk=False)
MAC_BIG_EXTERNAL = dict(MAC_STICK, DeviceIdentifier="disk5", TotalSize=1_000_204_886_016,
                        MediaName="WD Elements")

# Linux: a USB stick with a mounted partition, the system SSD, a partition, a big disk.
LINUX_STICK = {"name": "sdb", "path": "/dev/sdb", "type": "disk", "rm": True, "hotplug": True,
               "size": 32_017_047_552, "model": "Ultra", "mountpoints": [None],
               "children": [{"name": "sdb1", "type": "part", "mountpoints": ["/media/me/STICK"]}]}
LINUX_SYSTEM = {"name": "nvme0n1", "path": "/dev/nvme0n1", "type": "disk", "rm": False,
                "hotplug": False, "size": 512_110_190_592, "mountpoints": [None],
                "children": [{"name": "nvme0n1p1", "type": "part", "mountpoints": ["/boot/efi"]},
                             {"name": "nvme0n1p2", "type": "part", "mountpoints": ["/"]}]}
LINUX_PARTITION = {"name": "sdb1", "path": "/dev/sdb1", "type": "part", "rm": "1",
                   "hotplug": "1", "size": 32_000_000_000, "mountpoints": [None]}
LINUX_BIG_USB = dict(LINUX_STICK, size=2_000_398_934_016, children=[])


class MacChecks(unittest.TestCase):
    def test_a_usb_stick_is_accepted(self):
        self.assertEqual(write_image.check_macos(MAC_STICK, "disk3"), [])

    def test_the_internal_disk_is_refused(self):
        problems = write_image.check_macos(MAC_INTERNAL, "disk3")
        self.assertTrue(any("internal" in p for p in problems))
        self.assertTrue(any("system" in p for p in problems))

    def test_the_boot_container_is_refused(self):
        self.assertNotEqual(write_image.check_macos(MAC_CONTAINER, "disk3"), [])

    def test_a_partition_is_refused(self):
        self.assertTrue(any("partition" in p for p in write_image.check_macos(MAC_PARTITION, "disk3")))

    def test_a_big_disk_needs_force(self):
        self.assertTrue(any("FORCE" in p for p in write_image.check_macos(MAC_BIG_EXTERNAL, "disk3")))
        self.assertEqual(write_image.check_macos(MAC_BIG_EXTERNAL, "disk3", force=True), [])

    def test_force_never_allows_the_internal_disk(self):
        self.assertNotEqual(write_image.check_macos(MAC_INTERNAL, "disk3", force=True), [])


class LinuxChecks(unittest.TestCase):
    def test_a_usb_stick_is_accepted(self):
        self.assertEqual(write_image.check_linux(LINUX_STICK), [])

    def test_the_system_disk_is_refused(self):
        problems = write_image.check_linux(LINUX_SYSTEM)
        self.assertTrue(any("removable" in p for p in problems))
        self.assertTrue(any("system disk" in p for p in problems))

    def test_a_partition_is_refused(self):
        self.assertTrue(any("whole disk" in p for p in write_image.check_linux(LINUX_PARTITION)))

    def test_a_big_disk_needs_force(self):
        self.assertTrue(any("FORCE" in p for p in write_image.check_linux(LINUX_BIG_USB)))
        self.assertEqual(write_image.check_linux(LINUX_BIG_USB, force=True), [])

    def test_mounted_partitions_are_found(self):
        self.assertEqual(write_image.mountpoints(LINUX_STICK), ["/media/me/STICK"])


if __name__ == "__main__":
    unittest.main()
