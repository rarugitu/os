#!/usr/bin/env python3
"""
check_headers.py — the educational lint for Heniek (`make lint`)

What it does
------------
Heniek is written to be read and learned from, so PRD 0006 sets a few rules
that are easy to forget. This script checks them automatically:

    COM-1  Every source file starts with a header comment of at least 3 lines
           that explains what the file is for.
    COM-4  No "magic numbers": a hex literal with 3 or more digits (like
           0x0900_0000) must get a name with `const` (Rust). Raw addresses
           are fine in linker scripts (*.ld), where the memory map lives.
    LAY-1  No file is nested more than one directory deep (a/b.c is fine,
           a/b/c.c is not). .github/ is exempt: GitHub needs .github/workflows/.
    LAY-2  Each code directory has a README.md saying what lives there.

Each problem is printed as `file:line: message` (or `path: message` for the
layout rules), which most editors can jump to.

How it is used
--------------
Run it from the repository root:

    python3 tools/check_headers.py

It exits with status 0 and prints "lint OK (N files checked)" when everything
is fine, or status 1 after listing the problems.

Who calls it: the Makefile's `lint` target (PRD 0003), locally and in CI.
Standard library only; works with `python3 -I`.
"""

import argparse
import os
import re
import sys

# The top-level directories that hold Heniek's source code (PRD 0006 layout).
CODE_DIRECTORIES = ["cpu", "board", "drivers", "kernel", "lib", "user", "efi"]

# Files directly in the repository root that are also checked.
ROOT_SOURCE_FILES = ["linker.ld"]

# The kinds of files that count as source code.
SOURCE_SUFFIXES = (".rs", ".ld")

# A Rust character literal: 'a', '\n', '\x1b', '\u{1F600}'. A ' that doesn't
# start one is a lifetime, like 'static or 'a, which is ordinary code.
CHAR_LITERAL = re.compile(r"'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]+\}|.)|[^\\'])'")

# COM-1: how many lines the header comment needs, at least.
MIN_HEADER_LINES = 3

# COM-4: a hex number with three or more digits, e.g. 0x100 or 0x0900_0000.
# (Rust allows `_` between digits, to make long numbers easier to read.)
# `\b` (a "word boundary") stops us matching the middle of a name like abc0x123.
LONG_HEX_LITERAL = re.compile(r"\b0[xX][0-9a-fA-F_]{3,}")

# COM-4: lines that GIVE a number its name are allowed to contain it.
# In Rust that is a `const` (or `static`) item: `const UART_BASE: u64 = 0x0900_0000;`,
# or an assembly operand named in asm!/global_asm!: `stack_size = const 0x1000`.
NAMING_LINE = re.compile(r"^\s*(pub(\([\w:]+\))?\s+)?(const|static)\s+\w+\s*:|\b\w+\s*=\s*const\b")

# LAY-1: directories the depth check doesn't look inside. .git and build hold
# generated files; .github must be nested because GitHub requires it;
# __pycache__ is created by Python itself, and .claude by Claude Code (its
# settings, and copies of the repository for parallel work), never by us.
DEPTH_CHECK_SKIPS = {".git", "build", ".github", "__pycache__", ".claude"}


def strip_comments_and_strings(text):
    """
    Return the file's lines with every comment and string literal removed,
    leaving only the code. Line numbers stay the same, so problems can still
    be reported at the right place.

    (tools/count_lines.py has a similar scanner. Each tool keeps its own copy
    so it can run on its own, without importing the other.)
    """
    code_lines = []
    in_block_comment = False  # inside /* ... */, which can span lines
    for line in text.split("\n"):
        code = []  # the characters of this line that are real code
        i = 0
        while i < len(line):
            if in_block_comment:
                end = line.find("*/", i)
                if end == -1:
                    break  # the comment carries on to the next line
                in_block_comment = False
                i = end + 2
            elif line.startswith("/*", i):
                in_block_comment = True
                code.append(" ")  # keep words on either side apart
                i += 2
            elif line.startswith("//", i):
                break  # the rest of the line is a comment
            elif line[i] == '"' or CHAR_LITERAL.match(line, i):
                # Skip a string or character literal, keeping just its quotes.
                quote = line[i]
                i += 1
                while i < len(line) and line[i] != quote:
                    i += 2 if line[i] == "\\" else 1  # backslash escapes the next char
                i += 1
                code.append(quote + quote)
            else:
                code.append(line[i])
                i += 1
        code_lines.append("".join(code))
    return code_lines


def check_header(path, lines, problems):
    """COM-1: the first non-blank line must open a comment of 3+ lines."""
    # Find the first line that isn't blank.
    first = next((n for n, line in enumerate(lines) if line.strip()), None)
    if first is None:
        problems.append(f"{path}:1: file is empty; it needs a header comment (COM-1)")
        return

    start = lines[first].lstrip()
    if start.startswith("/*"):
        # A block comment: it runs until the line that contains "*/".
        if "*/" in start[2:]:
            last = first  # opened and closed on the same line: /* like this */
        else:
            last = first + 1
            while last < len(lines) - 1 and "*/" not in lines[last]:
                last += 1
        header_length = last - first + 1
    elif start.startswith("//"):
        # A run of // lines, one after another.
        last = first
        while last + 1 < len(lines) and lines[last + 1].lstrip().startswith("//"):
            last += 1
        header_length = last - first + 1
    else:
        problems.append(
            f"{path}:{first + 1}: file must start with a header comment explaining "
            f"what it does (COM-1)"
        )
        return

    if header_length < MIN_HEADER_LINES:
        problems.append(
            f"{path}:{first + 1}: header comment is only {header_length} line(s); "
            f"please write at least {MIN_HEADER_LINES} (COM-1)"
        )


def check_magic_numbers(path, text, problems):
    """COM-4: report hex literals with 3+ digits that haven't been given a name."""
    folder, name = os.path.split(os.path.normpath(path))
    if name.endswith(".ld"):
        return  # linker scripts are where the memory map's addresses live
    for number, code in enumerate(strip_comments_and_strings(text), start=1):
        if NAMING_LINE.search(code):
            continue  # this line gives the number a name: exactly what we want
        for literal in LONG_HEX_LITERAL.findall(code):
            problems.append(
                f"{path}:{number}: magic number {literal}; give it a name with `const` "
                f"and a comment saying what it means (COM-4)"
            )


def find_source_files():
    """List every source file the COM rules apply to, relative to the root."""
    files = [name for name in ROOT_SOURCE_FILES if os.path.isfile(name)]
    for directory in CODE_DIRECTORIES:
        for folder, _subfolders, names in os.walk(directory):
            files += [os.path.join(folder, n) for n in names if n.endswith(SOURCE_SUFFIXES)]
    return sorted(files)


def check_depth(problems):
    """LAY-1: no file may sit two or more directories below the root."""
    for folder, subfolders, names in os.walk("."):
        # Editing `subfolders` in place tells os.walk not to go into them.
        subfolders[:] = sorted(d for d in subfolders if d not in DEPTH_CHECK_SKIPS)
        for name in sorted(names):
            path = os.path.normpath(os.path.join(folder, name))
            if len(path.split(os.sep)) >= 3:
                problems.append(
                    f"{path}: nested too deeply; keep files at most one directory "
                    f"below the root (LAY-1)"
                )


def check_readmes(problems):
    """LAY-2: every code directory explains itself in a README.md."""
    for directory in CODE_DIRECTORIES:
        if os.path.isdir(directory) and not os.path.isfile(os.path.join(directory, "README.md")):
            problems.append(
                f"{directory}/README.md: missing; say what lives here and what to read first (LAY-2)"
            )


def main():
    parser = argparse.ArgumentParser(description="Check Heniek's comment and layout rules.")
    parser.add_argument("--root", default=".", help="repository root (default: current directory)")
    args = parser.parse_args()
    os.chdir(args.root)  # every path below is relative to the repository root

    problems = []
    source_files = find_source_files()
    for path in source_files:
        with open(path, encoding="utf-8", errors="replace") as source:
            text = source.read()
        check_header(path, text.split("\n"), problems)
        check_magic_numbers(path, text, problems)
    check_depth(problems)
    check_readmes(problems)

    for problem in problems:
        print(problem)
    if problems:
        print(f"lint FAILED: {len(problems)} problem(s) in {len(source_files)} files checked")
        return 1
    print(f"lint OK ({len(source_files)} files checked)")
    return 0


if __name__ == "__main__":
    sys.exit(main())
