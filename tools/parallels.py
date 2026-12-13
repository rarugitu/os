#!/usr/bin/env python3
"""
parallels.py — run Heniek in a Parallels Desktop VM and talk to its serial port

Parallels Desktop Standard has no command-line tool, so the VM is created
once by hand (`setup` prints the steps). After that, `run`:

  1. connects to the VM's serial port, a Unix socket that Parallels creates
     while the VM runs;
  2. if the VM isn't running, opens its .pvm bundle (which starts it in
     Parallels) and waits for the socket to appear;
  3. joins your terminal to the socket: what you type goes to Heniek, what
     Heniek prints appears here. Ctrl-] disconnects; the VM keeps running.

`run --stdio` does the same without touching the terminal settings, so the
test runner (tests/run.py) can drive the VM like it drives QEMU. It exits
when the VM closes the socket, e.g. after Heniek's `poweroff`.

Uses only the Python standard library (PRD 0007, HOST-1 to HOST-3).

Usage:
  python3 tools/parallels.py setup --iso build/parallels/heniek.iso --socket /tmp/heniek-serial.sock
  python3 tools/parallels.py run --vm ~/Parallels/Heniek.pvm --socket /tmp/heniek-serial.sock
"""

import argparse
import os
import select
import socket
import subprocess
import sys
import time

DISCONNECT_KEY = b"\x1d"      # Ctrl-]
START_TIMEOUT_SECONDS = 60

SETUP_STEPS = """\
One-time setup of the Heniek VM in Parallels Desktop (any edition):

 1. Parallels Desktop > File > New... > "Install Windows, Linux or macOS from an image file".
 2. Choose the image:      {iso}
    (If Parallels can't detect the OS: choose "Other Linux" / "Other OS" and continue.)
 3. Name it "Heniek" and tick "Customize settings before installation".
 4. In the configuration window:
      Hardware > CPU & Memory : 1 processor, 256 MB (more is fine)
      Hardware > Network       : remove it, or untick "Connected"
      Hardware > Add (+) > Serial Port, then set its source to "Socket",
                 the socket name to {socket},
                 and the mode to "Server" (Parallels creates the socket).
      Hardware > Boot Order    : CD/DVD first.
 5. Close the window and click Continue. The VM boots; its window says
    "Heniek EFI loader: starting Heniek.", then shows Heniek's console.
 6. From now on, run:  make parallels
    It rebuilds {iso} in place, starts the VM if needed, and connects
    this terminal to Heniek. If the VM was already running an older build,
    type `reboot` at the Heniek prompt to boot the new one.

Your VM is expected at {vm} (override with PARALLELS_VM=...).
"""


def connect(path):
    """Return a socket connected to Parallels' serial port, or None if it isn't there."""
    client = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    try:
        client.connect(path)
        return client
    except OSError:
        client.close()
        return None


def start_vm_and_connect(vm, path, quiet):
    """Connect, starting the VM first if needed. Exits with a hint on failure."""
    client = connect(path)
    if client:
        if not quiet:
            print("Connected to the running VM. (Type `reboot` in Heniek to boot a new build.)")
        return client
    if not os.path.isdir(vm):
        sys.exit(f"error: no VM at {vm}. Do the one-time setup first: make parallels-setup")
    if not quiet:
        print(f"Starting the VM ({vm})...")
    subprocess.run(["open", vm], check=False)
    deadline = time.monotonic() + START_TIMEOUT_SECONDS
    while time.monotonic() < deadline:
        client = connect(path)
        if client:
            return client
        time.sleep(0.5)
    sys.exit(f"error: the VM's serial socket {path} didn't appear. Is the VM started, and is "
             "its serial port set to that socket (make parallels-setup)?")


def pump(client, interactive):
    """Copy bytes both ways until the VM closes the socket or the user disconnects."""
    stdin = sys.stdin.fileno()
    stdout = sys.stdout.fileno()
    while True:
        readable, _, _ = select.select([client, stdin], [], [])
        if client in readable:
            data = client.recv(4096)
            if not data:
                return  # the VM closed the port (powered off or restarted)
            os.write(stdout, data)
        if stdin in readable:
            data = os.read(stdin, 1024)
            if not data:
                return  # our input ended (the test runner closed it)
            if interactive and DISCONNECT_KEY in data:
                return
            client.sendall(data)


def run(args):
    interactive = not args.stdio and sys.stdin.isatty()
    client = start_vm_and_connect(args.vm, args.socket, quiet=args.stdio)
    if not interactive:
        pump(client, interactive=False)
        return
    import termios
    import tty
    saved = termios.tcgetattr(sys.stdin)
    print("Connected to Heniek's serial port. Press Enter for a prompt; Ctrl-] disconnects.\r")
    try:
        tty.setraw(sys.stdin)  # every key goes straight to Heniek, as on a real serial line
        pump(client, interactive=True)
    finally:
        termios.tcsetattr(sys.stdin, termios.TCSADRAIN, saved)
        print("\nDisconnected. The VM is still running.")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    commands = parser.add_subparsers(dest="command", required=True)
    setup = commands.add_parser("setup", help="print the one-time VM setup steps")
    setup.add_argument("--iso", required=True)
    setup.add_argument("--socket", required=True)
    setup.add_argument("--vm", default=os.path.expanduser("~/Parallels/Heniek.pvm"))
    start = commands.add_parser("run", help="start the VM if needed and connect to Heniek")
    start.add_argument("--socket", required=True)
    start.add_argument("--vm", default=os.path.expanduser("~/Parallels/Heniek.pvm"))
    start.add_argument("--stdio", action="store_true", help="plain stdin/stdout, for tests")
    args = parser.parse_args()

    if args.command == "setup":
        print(SETUP_STEPS.format(iso=os.path.abspath(args.iso), socket=args.socket, vm=args.vm))
    else:
        run(args)


if __name__ == "__main__":
    main()
