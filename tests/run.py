#!/usr/bin/env python3
"""
run.py — Heniek's automated test runner (PRD 0003, TST-1 to TST-6)

What it does
------------
It boots the kernel in QEMU, types into the serial console, and checks that
what comes back matches what we expect. In other words, it pretends to be a
very patient person sitting at the terminal.

How it is used
--------------
`make test` calls it like this (you can run it by hand too):

    python3 tests/run.py --cmd "qemu-system-aarch64 ... -serial stdio" tests/boot.txt

For EACH case file it starts a brand-new QEMU, so one test file can never
leave the machine in a strange state for the next one. QEMU's standard input
and output are connected to the guest's serial port (UART), so:

    bytes we write to QEMU's stdin   ->  arrive at the guest's UART as "typed keys"
    bytes the guest sends to its UART ->  come out of QEMU's stdout for us to read

Case file format (one step per line)
------------------------------------
    # comment            lines starting with '#', and blank lines, are ignored
    < REGEX              wait until REGEX appears in the output (see below)
    > TEXT               type TEXT and press Enter (sends TEXT + "\\r")
    ~ TEXT               type TEXT exactly; Python escapes like \\x7f \\r \\x03 \\\\
                         are decoded first, and no Enter is added
    = N                  wait for QEMU to exit, and check its exit status is N
    ? REGEX              wait until REGEX appears on the guest's SCREEN (see below)
    ! COMMAND            give QEMU's monitor a command (see below)
    % CPU < N            QEMU must use less than N% of a CPU core (see below)

The single space after the marker is only a separator: everything after it
(including trailing spaces) is the TEXT or REGEX. A line containing only ">"
just presses Enter.

How matching works
------------------
All output is kept in one growing text buffer, with every "\\r" deleted, so the
guest's "\\r\\n" line endings look like plain "\\n". A `<` step searches the
buffer from where the PREVIOUS match ended, so a test can't accidentally match
old output twice. Regexes use re.MULTILINE: `^` and `$` match at line starts and
ends. Note that `$` also matches at the very end of what has arrived so far,
which is handy for prompts that don't end with a newline.

Reading the screen (`?` steps, PRD 0009 TST-15)
-----------------------------------------------
If a case file has `?` steps, the runner also opens QEMU's "monitor" (a
control console) on a Unix socket, by adding a `-monitor unix:...` option to
the QEMU command. For each `?` step it asks the monitor for a screenshot
(`screendump`), turns the pixels back into text with tools/screen_text.py,
and searches that text, again and again until the regex matches or the step
times out. The text is the whole screen, one line per character row, with
trailing spaces removed; `^` and `$` match at each row, and `\\Z` at the end
of the bottom row. Unlike `<` steps, `?` steps always look at the screen as
it is now, not "after the previous match".

Controlling QEMU (`!` steps, PRD 0010 TST-18)
---------------------------------------------
A `!` step talks to QEMU itself, as if someone used the virtual machine's
keyboard and mouse, or plugged a device in. Three forms:

    ! sendkey a          a human monitor command (`sendkey`, `mouse_move`,
                         `mouse_button`, `device_add`, `device_del`, ...);
                         it fails if QEMU answers with any text (an error)
    ! type echo hi       shorthand: press the keys for "echo hi", one by one
                         (no Enter: add `! sendkey ret`)
    ! {"execute": ...}   a raw QMP command, as JSON: for what the human
                         monitor can't do, like moving a tablet to an
                         absolute position (input-send-event)

The monitor is QMP ("QEMU Machine Protocol"): one JSON message per line on a
Unix socket. The runner adds the `-qmp unix:...` option when a case file has
`?` or `!` steps. `?` steps take their screenshots through it too.

Measuring CPU time (`%` steps, PRD 0011 TST-31)
-----------------------------------------------
`% CPU < 25` watches QEMU for MEASURE_SECONDS and fails if it used 25% of a
core or more: so a kernel that busy-waits (100%) instead of sleeping fails.
The time QEMU spent running comes from the operating system: /proc/PID/stat
on Linux, `ps -o time=` on macOS. The output read meanwhile is kept, as usual.

Who calls it: the Makefile's `test` target, locally and in CI.
Standard library only (PRD 0003 decision D1); works with `python3 -I`.
"""

import argparse
import codecs
import json
import os
import re
import selectors
import shlex
import socket
import subprocess
import sys
import tempfile
import time

# tools/screen_text.py reads screenshots. Found by path, so `python3 -I` works.
sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tools"))
import screen_text  # noqa: E402  (must come after the path is set)

# How long to wait, by default, for one step and for a whole case file (TST-1).
DEFAULT_STEP_TIMEOUT = 5.0
DEFAULT_FILE_TIMEOUT = 30.0

# How long to give QEMU to exit politely before we force it to stop.
KILL_GRACE_SECONDS = 2.0

# `?` steps: how long to wait between two screenshots.
SCREEN_POLL_SECONDS = 0.3

# `%` steps: how long to watch QEMU's CPU time.
MEASURE_SECONDS = 2.0

# `! type`: how long each key is held down, and the pause between keys. The
# guest polls its keyboard, so a key needs to be down long enough to be seen.
KEY_HOLD_MS = 30
KEY_PAUSE_SECONDS = 0.08

# `! type`: the QEMU key name for each character that isn't a plain letter
# or digit, and the characters typed with Shift held (US layout).
KEY_NAMES = {
    " ": "spc", "-": "minus", "=": "equal", "[": "bracket_left", "]": "bracket_right",
    "\\": "backslash", ";": "semicolon", "'": "apostrophe", "`": "grave_accent",
    ",": "comma", ".": "dot", "/": "slash",
}
SHIFTED = {
    "!": "1", "@": "2", "#": "3", "$": "4", "%": "5", "^": "6", "&": "7", "*": "8",
    "(": "9", ")": "0", "_": "-", "+": "=", "{": "[", "}": "]", "|": "\\", ":": ";",
    '"': "'", "~": "`", "<": ",", ">": ".", "?": "/",
}


class CaseError(Exception):
    """A step failed. The message explains what went wrong."""


class Step:
    """One parsed line of a case file, e.g. `< ^hello$` or `> echo hi`."""

    def __init__(self, number, line_number, marker, argument, source):
        self.number = number  # 1 for the first step, 2 for the second, ...
        self.line_number = line_number  # where it is in the file, for messages
        self.marker = marker  # one of '<', '>', '~', '=', '?', '!', '%'
        self.argument = argument  # the text after the marker, already prepared
        self.source = source  # the original line, for error messages

    def describe(self):
        """A short label such as '< ^hi$', used in PASS/FAIL messages."""
        return self.source


def parse_case_file(path):
    """
    Read a case file and turn each meaningful line into a Step.

    Problems in the file itself (an unknown marker, a bad regex) are reported
    straight away, before QEMU is started, so typos are easy to spot.
    """
    steps = []
    with open(path, encoding="utf-8") as case_file:
        lines = case_file.read().split("\n")

    for line_number, line in enumerate(lines, start=1):
        line = line.rstrip("\r")  # tolerate case files saved with CRLF endings
        if line.strip() == "" or line.startswith("#"):
            continue  # blank line or comment: nothing to do

        marker = line[0]
        # Everything after "marker + one space" is the argument. A lone marker
        # (like ">" on its own) means an empty argument.
        if len(line) == 1:
            rest = ""
        elif line[1] == " ":
            rest = line[2:]
        else:
            raise CaseError(f"{path}:{line_number}: expected a space after '{marker}'")

        where = f"{path}:{line_number}"
        if marker in "<?":
            try:
                argument = re.compile(rest, re.MULTILINE)
            except re.error as err:
                raise CaseError(f"{where}: bad regular expression: {err}")
        elif marker == ">":
            # Pressing Enter on a serial terminal sends a carriage return.
            argument = to_bytes(rest + "\r", where)
        elif marker == "~":
            argument = decode_escapes(rest, where)
        elif marker == "!":
            if rest.startswith("{"):
                try:
                    argument = json.loads(rest)
                except ValueError as err:
                    raise CaseError(f"{where}: bad JSON: {err}")
            elif rest.startswith("type "):
                argument = [key_name(ch, where) for ch in rest[len("type "):]]
            elif rest.strip():
                argument = rest
            else:
                raise CaseError(f"{where}: '!' needs a monitor command")
        elif marker == "=":
            try:
                argument = int(rest.strip())
            except ValueError:
                raise CaseError(f"{where}: '=' needs a whole number, got {rest!r}")
        elif marker == "%":
            found = re.fullmatch(r"CPU < (\d+)", rest.strip())
            if not found:
                raise CaseError(f"{where}: '%' needs 'CPU < N', got {rest!r}")
            argument = int(found.group(1))
        else:
            raise CaseError(f"{where}: unknown marker {marker!r} (use < > ~ = ? ! % or #)")

        steps.append(Step(len(steps) + 1, line_number, marker, argument, line))
    return steps


def key_name(ch, where):
    """The `sendkey` name for typing one character, e.g. "a", "shift-a", "spc"."""
    if ch in SHIFTED:
        return "shift-" + key_name(SHIFTED[ch], where)
    if ch.isascii() and ch.isupper():
        return "shift-" + ch.lower()
    if ch.isascii() and ch.isalnum():
        return ch
    if ch in KEY_NAMES:
        return KEY_NAMES[ch]
    raise CaseError(f"{where}: don't know which key types {ch!r}")


def decode_escapes(text, where):
    """
    Turn Python-style escapes into real bytes: "\\x7f" becomes byte 0x7f
    (Backspace/Delete), "\\x03" becomes Ctrl-C, "\\\\" becomes one backslash.
    """
    try:
        decoded = codecs.decode(to_bytes(text, where), "unicode_escape")
    except (UnicodeError, ValueError) as err:
        raise CaseError(f"{where}: bad escape sequence: {err}")
    return to_bytes(decoded, where)


def to_bytes(text, where):
    """Text to bytes, one byte per character. The guest only understands plain bytes."""
    try:
        return text.encode("latin-1")
    except UnicodeEncodeError:
        raise CaseError(f"{where}: only ASCII/latin-1 characters can be typed (use \\xNN escapes)")


class Qemu:
    """
    A running QEMU process plus everything it has printed so far.

    The output is read "without blocking": we ask the operating system to tell
    us when new bytes are ready (the `selectors` module), so we never get stuck
    waiting for a line that QEMU hasn't finished printing yet.
    """

    def __init__(self, command):
        self.process = subprocess.Popen(
            command,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,  # QEMU's own error messages go in the transcript too
        )
        self.fd = self.process.stdout.fileno()
        os.set_blocking(self.fd, False)
        self.selector = selectors.DefaultSelector()
        self.selector.register(self.fd, selectors.EVENT_READ)
        self.output = ""  # everything received so far, with "\r" removed
        self.match_end = 0  # where the previous `<` match ended in self.output
        self.at_eof = False  # True once QEMU has closed its output (it exited)

    def read_some(self, deadline):
        """
        Wait until new output arrives or `deadline` (a time.monotonic() value)
        passes, then add whatever arrived to self.output.
        """
        remaining = deadline - time.monotonic()
        if remaining <= 0 or self.at_eof:
            return
        for _key, _events in self.selector.select(timeout=remaining):
            try:
                chunk = os.read(self.fd, 4096)
            except BlockingIOError:
                continue  # woken up but nothing to read after all; try again later
            if chunk == b"":
                self.at_eof = True  # empty read = the other end closed: QEMU exited
                self.selector.unregister(self.fd)
                return
            # latin-1 maps every byte to exactly one character, so decoding can
            # never fail, even on binary garbage. Then drop the "\r" characters.
            self.output += chunk.decode("latin-1").replace("\r", "")

    def send(self, data):
        """Write bytes to the guest's UART in one go (QEMU slows us down if needed)."""
        try:
            self.process.stdin.write(data)
            self.process.stdin.flush()
        except (BrokenPipeError, OSError):
            raise CaseError("QEMU exited before the input could be sent")

    def stop(self):
        """Make sure QEMU is gone: ask nicely first, then insist."""
        if self.process.poll() is None:
            self.process.terminate()
            try:
                self.process.wait(timeout=KILL_GRACE_SECONDS)
            except subprocess.TimeoutExpired:
                self.process.kill()
                self.process.wait()
        for stream in (self.process.stdin, self.process.stdout):
            try:
                stream.close()
            except OSError:
                pass  # closing a pipe to a dead process can complain; that's fine
        self.selector.close()


class Monitor:
    """
    QEMU's control socket, speaking QMP: we send one JSON object per line,
    and QEMU answers with {"return": ...} or {"error": ...}. It may also send
    {"event": ...} lines at any moment (e.g. "the guest reset"): we skip them.
    """

    def __init__(self, folder):
        self.socket_path = os.path.join(folder, "qmp.sock")
        self.screenshot_path = os.path.join(folder, "screen.ppm")
        self.connection = None
        self.received = b""

    def qemu_options(self):
        """The QEMU options that create the socket (wait=off: don't wait for us)."""
        return ["-qmp", f"unix:{self.socket_path},server=on,wait=off"]

    def read_message(self, deadline):
        """Read one JSON line from QEMU."""
        while b"\n" not in self.received:
            self.connection.settimeout(max(0.01, deadline - time.monotonic()))
            try:
                chunk = self.connection.recv(4096)
            except socket.timeout:
                raise CaseError("QEMU's monitor didn't answer")
            if not chunk:
                raise CaseError("QEMU's monitor closed the connection")
            self.received += chunk
        line, self.received = self.received.split(b"\n", 1)
        return json.loads(line)

    def execute(self, command, deadline):
        """Send a QMP command (a dict) and return its answer's "return" value."""
        if self.connection is None:
            self.connection = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            self.connection.connect(self.socket_path)
            self.read_message(deadline)  # QEMU's greeting; then QMP wants this handshake:
            self.execute({"execute": "qmp_capabilities"}, deadline)
        self.connection.sendall(json.dumps(command).encode() + b"\n")
        while True:
            answer = self.read_message(deadline)
            if "error" in answer:
                raise CaseError(f"QEMU's monitor said: {answer['error'].get('desc', answer)}")
            if "return" in answer:
                return answer["return"]

    def human(self, command_line, deadline):
        """A human-monitor command, e.g. "sendkey a". Any answer text is an error."""
        answer = self.execute({"execute": "human-monitor-command",
                               "arguments": {"command-line": command_line}}, deadline)
        if answer.strip():
            raise CaseError(f"QEMU's monitor said: {answer.strip()}")

    def screen_lines(self, deadline):
        """Take a screenshot and return the text on it."""
        self.execute({"execute": "screendump", "arguments": {"filename": self.screenshot_path}},
                     deadline)
        return screen_text.screen_lines(self.screenshot_path)

    def close(self):
        if self.connection is not None:
            self.connection.close()


def control_qemu(qemu, monitor, step, step_timeout, file_deadline):
    """A `!` step: send a command to QEMU's monitor (see "Controlling QEMU" above)."""
    deadline = min(time.monotonic() + step_timeout, file_deadline)
    if isinstance(step.argument, dict):
        monitor.execute(step.argument, deadline)
    elif isinstance(step.argument, list):  # `! type TEXT`: one key at a time
        for key in step.argument:
            monitor.human(f"sendkey {key} {KEY_HOLD_MS}", deadline)
            # Keep reading the serial output meanwhile, so QEMU never blocks on it.
            qemu.read_some(time.monotonic() + KEY_PAUSE_SECONDS)
    else:
        monitor.human(step.argument, deadline)


def wait_for_screen(qemu, monitor, step, step_timeout, file_deadline):
    """A `?` step: take screenshots until the regex matches the screen's text."""
    deadline = min(time.monotonic() + step_timeout, file_deadline)
    while True:
        # Keep reading the serial output meanwhile, so QEMU never blocks on it.
        qemu.read_some(time.monotonic() + SCREEN_POLL_SECONDS)
        text = "\n".join(monitor.screen_lines(deadline))
        if step.argument.search(text):
            return
        if qemu.at_eof:
            raise CaseError("QEMU exited before the text appeared on the screen")
        if time.monotonic() >= deadline:
            error = timeout_error(step_timeout, file_deadline)
            shown = "\n".join("    | " + line for line in text.split("\n"))
            raise CaseError(f"{error}; the screen shows:\n{shown}")


def wait_for_regex(qemu, step, step_timeout, file_deadline):
    """A `<` step: wait until the regex matches output after the previous match."""
    pattern = step.argument
    deadline = min(time.monotonic() + step_timeout, file_deadline)
    while True:
        found = pattern.search(qemu.output, qemu.match_end)
        if found:
            qemu.match_end = found.end()  # the next `<` step starts searching here
            return
        if qemu.at_eof:
            try:
                status = qemu.process.wait(timeout=KILL_GRACE_SECONDS)
            except subprocess.TimeoutExpired:
                status = "unknown"  # it closed its output but is still running
            raise CaseError(f"QEMU exited (status {status}) before the text appeared")
        if time.monotonic() >= deadline:
            raise timeout_error(step_timeout, file_deadline)
        qemu.read_some(deadline)


def wait_for_exit(qemu, step, step_timeout, file_deadline):
    """An `=` step: wait for QEMU to exit and check its exit status (TST-5)."""
    deadline = min(time.monotonic() + step_timeout, file_deadline)
    # Keep reading while we wait. If nobody reads QEMU's output, the pipe can
    # fill up and QEMU would get stuck writing to it, and never exit.
    while not qemu.at_eof and time.monotonic() < deadline:
        qemu.read_some(deadline)
    try:
        status = qemu.process.wait(timeout=max(0.0, deadline - time.monotonic()))
    except subprocess.TimeoutExpired:
        raise timeout_error(step_timeout, file_deadline, what="waiting for QEMU to exit")
    if status != step.argument:
        raise CaseError(f"QEMU exited with status {status}, expected {step.argument}")


def cpu_seconds(pid):
    """How many seconds of CPU time process `pid` has used so far, all threads together."""
    stat_path = f"/proc/{pid}/stat"
    if os.path.exists(stat_path):  # Linux
        with open(stat_path, encoding="latin-1") as stat:
            # The name, in parentheses, may contain spaces: split after it.
            # Then fields 14 and 15 (user and system time) are at 11 and 12.
            fields = stat.read().rsplit(")", 1)[1].split()
        return (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK")
    # macOS (and other Unixes): `ps` prints it as [[DD-]HH:]MM:SS.ss
    text = subprocess.run(["ps", "-o", "time=", "-p", str(pid)], capture_output=True,
                          text=True, check=True).stdout.strip()
    days, _, clock = text.rpartition("-")
    seconds = 0.0
    for part in clock.split(":"):
        seconds = seconds * 60 + float(part)
    return seconds + (int(days) * 86400 if days else 0)


def check_cpu(qemu, step):
    """`% CPU < N`: watch QEMU for MEASURE_SECONDS, reading its output meanwhile."""
    before, started = cpu_seconds(qemu.process.pid), time.monotonic()
    deadline = started + MEASURE_SECONDS
    while time.monotonic() < deadline and not qemu.at_eof:
        qemu.read_some(deadline)
    used = cpu_seconds(qemu.process.pid) - before
    percent = 100 * used / (time.monotonic() - started)
    if percent >= step.argument:
        raise CaseError(f"QEMU used {percent:.0f}% of a CPU core, the limit is {step.argument}%")


def timeout_error(step_timeout, file_deadline, what="timeout"):
    """Build a message saying which timeout (the step's or the file's) ran out."""
    if time.monotonic() >= file_deadline:
        return CaseError(f"{what}: the whole case file took too long (overall timeout)")
    return CaseError(f"{what} after {step_timeout:.1f} s")


def run_case_file(path, command, args):
    """
    Run every step of one case file against a fresh QEMU.
    Returns (passed, message, transcript); transcript is None if QEMU never started.
    """
    started = time.monotonic()
    file_deadline = started + args.file_timeout

    try:
        steps = parse_case_file(path)
    except (CaseError, OSError) as err:
        return False, str(err), None  # None: QEMU never ran, so there's no transcript

    # `?` and `!` steps need QEMU's monitor, in a fresh temporary folder per case file.
    folder = tempfile.TemporaryDirectory(prefix="heniek-qemu-")
    monitor = None
    if any(step.marker in "?!" for step in steps):
        monitor = Monitor(folder.name)
        command = command + monitor.qemu_options()

    try:
        qemu = Qemu(command)
    except OSError as err:  # e.g. qemu-system-aarch64 isn't installed
        folder.cleanup()
        return False, f"{path}: could not start QEMU: {err}", None

    current = None
    try:
        for step in steps:
            current = step
            if args.verbose:
                print(f"  [{path}:{step.line_number}] step {step.number}: {step.source}", flush=True)
            if step.marker == "<":
                wait_for_regex(qemu, step, args.step_timeout, file_deadline)
            elif step.marker in (">", "~"):
                qemu.send(step.argument)
            elif step.marker == "=":
                wait_for_exit(qemu, step, args.step_timeout, file_deadline)
            elif step.marker == "?":
                wait_for_screen(qemu, monitor, step, args.step_timeout, file_deadline)
            elif step.marker == "!":
                control_qemu(qemu, monitor, step, args.step_timeout, file_deadline)
            elif step.marker == "%":
                check_cpu(qemu, step)
        passed, message = True, f"({time.monotonic() - started:.1f} s)"
    except (CaseError, OSError, ValueError) as err:  # OSError: no monitor socket; ValueError: bad JSON from it
        where = f"{path}:{current.line_number}: step {current.number} ({current.describe()})"
        passed, message = False, f"{where}: {err}"
    finally:
        if monitor is not None:
            monitor.close()
        qemu.stop()
        folder.cleanup()

    return passed, message, qemu.output


def printable(text):
    """
    Make the transcript safe to print: control characters (other than newline
    and tab), such as the terminal escape codes a line editor sends, are shown
    as \\xNN instead of moving your cursor around.
    """
    return "".join(
        ch if ch in "\n\t" or 32 <= ord(ch) < 127 or ord(ch) >= 160 else f"\\x{ord(ch):02x}"
        for ch in text
    )


def print_transcript(path, transcript):
    """Show everything the guest printed, so a failure can be understood (TST-6)."""
    print(f"----- serial transcript of {path} (begin) -----")
    if transcript == "":
        print("    (QEMU printed nothing)")
    else:
        for line in printable(transcript).split("\n"):
            print("    " + line)
    print(f"----- serial transcript of {path} (end) -----", flush=True)


def main():
    parser = argparse.ArgumentParser(
        description="Boot Heniek in QEMU and check its serial output against case files."
    )
    parser.add_argument("--cmd", required=True, help="the full QEMU command line, as one string")
    parser.add_argument("--step-timeout", type=float, default=DEFAULT_STEP_TIMEOUT,
                        help="seconds to wait for each '<' or '=' step (default: %(default)s)")
    parser.add_argument("--file-timeout", type=float, default=DEFAULT_FILE_TIMEOUT,
                        help="seconds allowed for a whole case file (default: %(default)s)")
    parser.add_argument("--verbose", action="store_true", help="print each step as it runs")
    parser.add_argument("case_files", nargs="+", metavar="CASEFILE")
    args = parser.parse_args()

    # shlex splits the command the way a shell would, so quotes work as expected.
    command = shlex.split(args.cmd)

    failures = 0
    for path in args.case_files:
        passed, message, transcript = run_case_file(path, command, args)
        if passed:
            print(f"PASS {path} {message}", flush=True)
        else:
            failures += 1
            print(f"FAIL {message}", flush=True)
            if transcript is not None:
                print_transcript(path, transcript)

    total = len(args.case_files)
    print(f"{total - failures} of {total} case file(s) passed", flush=True)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
