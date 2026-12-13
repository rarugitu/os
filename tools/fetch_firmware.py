#!/usr/bin/env python3
"""
fetch_firmware.py — download the Raspberry Pi firmware and check its hashes

`make sdcard` runs this to fill build/rpi4/boot/ with the firmware files the
Pi needs before it can load kernel8.img (PRD 0004 RPI-5a):

  1. read the release tag and the expected SHA-256 of every file from
     board/rpi4-firmware.sha256,
  2. download each file from that tag of github.com/raspberrypi/firmware,
     unless a cached copy with the right hash is already there,
  3. stop with an error if any hash doesn't match: a corrupted or
     unexpected file never ends up on the SD card.

Uses only the Python standard library.

Usage:
  python3 tools/fetch_firmware.py --hashes board/rpi4-firmware.sha256 \\
      --cache build/firmware-cache --out build/rpi4/boot
"""

import argparse
import hashlib
import shutil
import sys
import urllib.request
from pathlib import Path

URL_TEMPLATE = "https://raw.githubusercontent.com/raspberrypi/firmware/{tag}/boot/{path}"


def read_hash_file(path):
    """Return (tag, [(sha256, file_path), ...]) from a hash file."""
    tag = None
    files = []
    for line in Path(path).read_text().splitlines():
        line = line.strip()
        if line.startswith("# tag:"):
            tag = line.split(":", 1)[1].strip()
        elif line and not line.startswith("#"):
            digest, name = line.split()
            files.append((digest, name))
    if tag is None:
        sys.exit(f"{path}: no '# tag: ...' line")
    return tag, files


def sha256_of(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def download(url, destination):
    """Fetch a URL into a file, writing to a temporary name first."""
    destination.parent.mkdir(parents=True, exist_ok=True)
    partial = destination.with_name(destination.name + ".part")
    print(f"  downloading {url}")
    with urllib.request.urlopen(url, timeout=60) as response, open(partial, "wb") as out:
        shutil.copyfileobj(response, out)
    partial.replace(destination)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    parser.add_argument("--hashes", required=True, help="the board's .sha256 file")
    parser.add_argument("--cache", required=True, help="where downloads are kept between builds")
    parser.add_argument("--out", required=True, help="the boot folder to copy the files into")
    args = parser.parse_args()

    tag, files = read_hash_file(args.hashes)
    cache = Path(args.cache) / tag
    out = Path(args.out)
    print(f"Raspberry Pi firmware, release {tag}:")

    failed = False
    for expected, name in files:
        cached = cache / name
        if not cached.exists() or sha256_of(cached) != expected:
            try:
                download(URL_TEMPLATE.format(tag=tag, path=name), cached)
            except OSError as error:
                sys.exit(f"error: could not download {name}: {error}")
        actual = sha256_of(cached)
        if actual != expected:
            print(f"  MISMATCH {name}\n    expected {expected}\n    got      {actual}")
            cached.unlink()  # don't keep a bad file in the cache
            failed = True
            continue
        target = out / name
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(cached, target)
        print(f"  ok       {name}")

    if failed:
        sys.exit("error: firmware hash mismatch (see above); nothing was trusted")


if __name__ == "__main__":
    main()
