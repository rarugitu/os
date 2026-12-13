#!/usr/bin/env python3
"""
write_image.py — write grazie.img to a USB stick or SD card, carefully

Writing a disk image is one command, `dd`, but a typo in the disk name can
wipe the wrong disk. So before running anything, this script asks the
operating system about the disk and refuses unless it looks like a USB stick
or SD card (PRD 0008 WR-2 to WR-5):

  - it's a whole disk (not one partition), external and removable or ejectable;
  - it isn't the disk the computer is running from;
  - it's at most 256 GB (FORCE=1 lifts only this check, for big sticks);
  - you type its name to confirm.

Then it prints and runs the same commands you'd type by hand. On macOS:

  diskutil unmountDisk /dev/disk4
  sudo dd if=build/rpi4/grazie.img of=/dev/rdisk4 bs=4m
  sync
  diskutil eject /dev/disk4

(/dev/rdisk4 is the "raw" device: writing to it skips a buffer and is much
faster.) On Linux it uses lsblk for the checks and `dd ... conv=fsync`.

Without --disk, it lists the external disks and stops.

Usage:
  python3 tools/write_image.py --image build/rpi4/grazie.img --disk /dev/disk4
"""

import argparse
import json
import platform
import plistlib
import re
import shlex
import subprocess
import sys

MAX_SIZE = 256 * 1000 * 1000 * 1000   # 256 GB: bigger than any stick you'd use for this
SYSTEM_MOUNTS = {"/", "/boot", "/boot/efi", "/home", "/usr", "/var", "[SWAP]"}


def human_size(size):
    return f"{size / 1e9:.1f} GB"


# ---- The checks. They only look at what the OS reported, so tests can feed
# them recorded answers (tests/test_write_image.py); they never touch a disk.

def check_macos(info, boot_disk, force=False):
    """Problems with a disk, given `diskutil info -plist` (as a dict). Empty = OK."""
    problems = []
    name = info.get("DeviceIdentifier", "?")
    if not info.get("WholeDisk"):
        problems.append(f"{name} is a partition: give the whole disk (e.g. disk4, not disk4s1)")
    if info.get("Internal", True):
        problems.append(f"{name} is an internal disk")
    if info.get("VirtualOrPhysical") == "Virtual":
        problems.append(f"{name} is a virtual disk (e.g. an APFS container), not a stick")
    if not (info.get("Removable") or info.get("Ejectable")
            or info.get("RemovableMediaOrExternalDevice")):
        problems.append(f"{name} is neither removable nor ejectable")
    if name in (boot_disk, "disk0"):
        problems.append(f"{name} holds the system you're running")
    size = info.get("TotalSize") or info.get("Size") or 0
    if size > MAX_SIZE and not force:
        problems.append(f"{name} is {human_size(size)}, more than {human_size(MAX_SIZE)} "
                        "(run with FORCE=1 if it really is your stick)")
    return problems


def check_linux(info, force=False):
    """Problems with a disk, given its entry from `lsblk -J -b ...` (as a dict)."""
    problems = []
    name = info.get("path") or info.get("name", "?")

    def flag(value):                 # lsblk prints true/false, or "1"/"0" in older versions
        return value in (True, 1, "1", "true")

    if info.get("type") != "disk":
        problems.append(f"{name} is a {info.get('type')}: give the whole disk (e.g. /dev/sdb)")
    if not (flag(info.get("rm")) or flag(info.get("hotplug"))):
        problems.append(f"{name} is neither removable nor hot-pluggable")
    for mount in mountpoints(info):
        if mount in SYSTEM_MOUNTS:
            problems.append(f"{name} has {mount} on it: it's a system disk")
    size = int(info.get("size") or 0)
    if size > MAX_SIZE and not force:
        problems.append(f"{name} is {human_size(size)}, more than {human_size(MAX_SIZE)} "
                        "(run with FORCE=1 if it really is your stick)")
    return problems


def mountpoints(info):
    """Every place where the disk or one of its partitions is mounted."""
    found = [m for m in info.get("mountpoints") or [info.get("mountpoint")] if m]
    for child in info.get("children") or []:
        found += mountpoints(child)
    return found


# ---- Asking the OS, and running commands.

def run(command, capture=False):
    print("$ " + " ".join(shlex.quote(part) for part in command), flush=True)
    result = subprocess.run(command, capture_output=capture, check=False)
    if result.returncode != 0:
        sys.exit(f"error: that command failed (exit status {result.returncode})")
    return result.stdout


def ask(command):
    return subprocess.run(command, capture_output=True, check=True).stdout


def confirm(identifier, description):
    print(f"\nThis ERASES everything on {identifier}: {description}")
    answer = input(f"Type {identifier} to continue, anything else to stop: ").strip()
    if answer != identifier:
        sys.exit("Stopped; nothing was written.")


def write_macos(image, disk, force):
    identifier = re.sub(r"^(/dev/)?r?", "", disk)       # /dev/rdisk4 -> disk4
    try:
        info = plistlib.loads(ask(["diskutil", "info", "-plist", identifier]))
    except subprocess.CalledProcessError:
        sys.exit(f"error: no disk called {identifier}. Run `diskutil list external` to see them.")
    boot = plistlib.loads(ask(["diskutil", "info", "-plist", "/"])).get("ParentWholeDisk")
    problems = check_macos(info, boot, force)
    if problems:
        sys.exit("error: not writing to this disk:\n  - " + "\n  - ".join(problems))
    size = info.get("TotalSize") or info.get("Size") or 0
    confirm(identifier, f"{info.get('MediaName', 'unnamed')}, {human_size(size)}")
    run(["diskutil", "unmountDisk", f"/dev/{identifier}"])
    print("(Writing 64 MiB; press Ctrl-T to see dd's progress.)")
    run(["sudo", "dd", f"if={image}", f"of=/dev/r{identifier}", "bs=4m"])
    run(["sync"])
    run(["diskutil", "eject", f"/dev/{identifier}"])


def write_linux(image, disk, force):
    columns = "NAME,PATH,TYPE,RM,HOTPLUG,SIZE,MODEL,MOUNTPOINTS"
    try:
        info = json.loads(ask(["lsblk", "-J", "-b", "-o", columns, disk]))["blockdevices"][0]
    except (subprocess.CalledProcessError, IndexError, KeyError):
        sys.exit(f"error: no disk called {disk}. Run `lsblk -d -o NAME,SIZE,RM,TRAN,MODEL`.")
    problems = check_linux(info, force)
    if problems:
        sys.exit("error: not writing to this disk:\n  - " + "\n  - ".join(problems))
    confirm(disk, f"{info.get('model') or 'unnamed'}, {human_size(int(info['size']))}")
    for mount in mountpoints(info):
        run(["sudo", "umount", mount])
    run(["sudo", "dd", f"if={image}", f"of={disk}", "bs=4M", "conv=fsync", "status=progress"])
    run(["sync"])


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    parser.add_argument("--image", required=True, help="the disk image (grazie.img)")
    parser.add_argument("--disk", help="the stick, e.g. /dev/disk4 (macOS) or /dev/sdb (Linux)")
    parser.add_argument("--force", action="store_true", help="allow disks over 256 GB")
    args = parser.parse_args()
    system = platform.system()

    if not args.disk:
        print("Which disk is your USB stick? Here are the external disks:\n", flush=True)
        if system == "Darwin":
            subprocess.run(["diskutil", "list", "external", "physical"], check=False)
            print("\nThen run, for example:  make usb DISK=/dev/disk4")
        else:
            subprocess.run(["lsblk", "-d", "-o", "NAME,SIZE,RM,TRAN,MODEL"], check=False)
            print("\nThen run, for example:  make usb DISK=/dev/sdb")
        sys.exit(1)

    if system == "Darwin":
        write_macos(args.image, args.disk, args.force)
    elif system == "Linux":
        write_linux(args.image, args.disk, args.force)
    else:
        sys.exit("error: use balenaEtcher or Raspberry Pi Imager on this system (docs/usb.md)")
    print("\nDone. Put the stick in the Pi (with the SD slot empty) and power it on.")


if __name__ == "__main__":
    main()
