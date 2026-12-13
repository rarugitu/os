#!/usr/bin/env python3
"""
count_lines.py — count Heniek's code lines for the line budget (`make loc`)

What it does
------------
Heniek has a budget for how many lines of code it may contain (PRD 0000,
*Size budgets*). Only CODE lines count. Comments and blank lines are free, so
there is never a reason to shorten an explanation to fit the budget (PRD 0006).

A line is classified as:
    code     it has at least one character that is not a comment or space,
             e.g. `x = 1; /* set x */` is a code line
    comment  it has comment text but no code, e.g. `// explain why`
    blank    nothing but spaces

Rust uses `// ...` (to the end of the line; `///` and `//!` are documentation
comments, still comments) and `/* ... */` (which may span many lines); linker
scripts use `/* ... */`, so one simple scanner handles both. Text inside
"string literals" is treated as code, so a `//` inside a string doesn't start
a comment. The assembly inside global_asm!() is in strings, so it counts as
code, as it should.

How it is used
--------------
    python3 tools/count_lines.py --max 1000 cpu board drivers kernel lib user linker.ld

Each PATH is a file, or a directory that is searched (recursively) for
*.rs and *.ld files. It prints a table per top-level directory and
exits with status 1 if the total number of code lines is above --max.

Who calls it: the Makefile's `loc` target (PRD 0003), locally and in CI.
Standard library only; works with `python3 -I`.
"""

import argparse
import os
import re
import sys

# The kinds of files that count as Heniek source code.
SOURCE_SUFFIXES = (".rs", ".ld")

# A Rust character literal: 'a', '\n', '\x1b', '\u{1F600}'. A ' that doesn't
# start one is a lifetime, like 'static or 'a, which is ordinary code.
CHAR_LITERAL = re.compile(r"'(?:\\(?:x[0-9a-fA-F]{2}|u\{[0-9a-fA-F]+\}|.)|[^\\'])'")

# Directories we never look inside when scanning: version-control data and
# build output (generated files aren't code anybody wrote).
SKIPPED_DIRECTORIES = {".git", "build"}


def classify_lines(text):
    """
    Read a whole file's text and return a list with one entry per line:
    "code", "comment" or "blank".

    We walk through each line one character at a time, remembering whether we
    are inside a /* ... */ comment (that can continue onto the next lines).
    """
    kinds = []
    in_block_comment = False  # are we inside /* ... */ ?

    for line in text.split("\n"):
        has_code = False
        has_comment = in_block_comment  # a line inside /* ... */ is comment
        i = 0
        while i < len(line):
            if in_block_comment:
                end = line.find("*/", i)
                if end == -1:
                    break  # the comment continues on the next line
                in_block_comment = False
                i = end + 2  # carry on after the "*/"
            elif line.startswith("/*", i):
                in_block_comment = True
                has_comment = True
                i += 2
            elif line.startswith("//", i):
                has_comment = True
                break  # a // comment runs to the end of the line
            elif line[i] == '"' or CHAR_LITERAL.match(line, i):
                # A string or character literal: it's code, and anything that
                # looks like a comment inside it isn't one. Skip to the
                # matching quote (a backslash escapes the next character).
                has_code = True
                quote = line[i]
                i += 1
                while i < len(line) and line[i] != quote:
                    i += 2 if line[i] == "\\" else 1
                i += 1
            elif line[i].isspace():
                i += 1
            else:
                has_code = True
                i += 1

        if has_code:
            kinds.append("code")
        elif has_comment:
            kinds.append("comment")
        else:
            kinds.append("blank")

    # A file that ends with a newline gives an empty last "line"; drop it so
    # we count what a text editor would show.
    if text.endswith("\n"):
        kinds.pop()
    return kinds


def find_source_files(paths):
    """Expand the PATH arguments into a sorted list of source files."""
    found = set()
    for path in paths:
        if os.path.isfile(path):
            found.add(os.path.normpath(path))
        elif os.path.isdir(path):
            for folder, subfolders, files in os.walk(path):
                # Editing `subfolders` in place tells os.walk not to go into them.
                subfolders[:] = [d for d in subfolders if d not in SKIPPED_DIRECTORIES]
                for name in files:
                    if name.endswith(SOURCE_SUFFIXES):
                        found.add(os.path.normpath(os.path.join(folder, name)))
        else:
            print(f"count_lines.py: {path}: no such file or directory", file=sys.stderr)
            sys.exit(2)
    return sorted(found)


def group_name(path):
    """Which table row a file belongs to: its top-level directory, or (root)."""
    relative = os.path.relpath(path)
    if relative.startswith(".."):
        return os.path.dirname(path)  # outside the current directory: use its folder
    parts = relative.split(os.sep)
    return parts[0] if len(parts) > 1 else "(root)"


def main():
    parser = argparse.ArgumentParser(description="Count code lines (not blank, not only comment).")
    parser.add_argument("--max", type=int, required=True, help="the code-line budget")
    parser.add_argument("paths", nargs="+", metavar="PATH", help="files or directories to count")
    args = parser.parse_args()

    # totals[group] = {"files": ..., "code": ..., "comment": ..., "blank": ...}
    totals = {}
    for path in find_source_files(args.paths):
        with open(path, encoding="utf-8", errors="replace") as source:
            kinds = classify_lines(source.read())
        row = totals.setdefault(group_name(path), {"files": 0, "code": 0, "comment": 0, "blank": 0})
        row["files"] += 1
        for kind in kinds:
            row[kind] += 1

    # Add up every row to get the grand total.
    grand = {"files": 0, "code": 0, "comment": 0, "blank": 0}
    for row in totals.values():
        for key in grand:
            grand[key] += row[key]

    # Print the table, e.g.  "kernel        3     120      200      40"
    line_format = "{:<12} {:>6} {:>8} {:>9} {:>7}"
    print(line_format.format("directory", "files", "code", "comment", "blank"))
    for name in sorted(totals):
        row = totals[name]
        print(line_format.format(name, row["files"], row["code"], row["comment"], row["blank"]))
    print(line_format.format("total", grand["files"], grand["code"], grand["comment"], grand["blank"]))
    print()

    # The comment-to-code ratio is just for information (PRD 0006): higher
    # usually means friendlier code for learners.
    if grand["code"]:
        ratio = grand["comment"] / grand["code"]
        print(f"comment-to-code ratio: {ratio:.2f} (comment lines per code line, for information)")

    if grand["code"] > args.max:
        print(f"OVER BUDGET: {grand['code']} / {args.max} code lines")
        return 1
    print(f"OK: {grand['code']} / {args.max} code lines")
    return 0


if __name__ == "__main__":
    sys.exit(main())
