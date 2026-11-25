#!/usr/bin/env python3
"""Fails if a label in Kapelle's QML could treat its text as rich text.

A Label, Heading or Text whose `text:` isn't a plain string literal shows
something that came from outside: a title, a path, what an agent wrote. Qt
guesses the format of such text, and text that looks like HTML is rendered
as HTML, images fetched from the network included. Every such label must
say `textFormat:` itself. (TextEdit and TextArea are always given one.)

    tools/check-qml-text.py        # exit 1 and a list, or exit 0
"""
import pathlib
import re
import sys

root = pathlib.Path(__file__).resolve().parent.parent / "crates/app/src/qml"
opening = re.compile(r"^\s*(QQC2\.Label|Kirigami\.Heading|Text|QQC2\.TextField|RenameField)\s*\{\s*$")
literal = re.compile(r'^\s*text:\s*"(?:[^"\\]|\\.)*"\s*$')
problems = []
for path in sorted(root.rglob("*.qml")):
    lines = path.read_text().splitlines()
    for start, line in enumerate(lines):
        kind = opening.match(line)
        if not kind or kind.group(1) in ("QQC2.TextField", "RenameField"):
            continue
        depth, block = 0, []
        for inner in lines[start:]:
            depth += inner.count("{") - inner.count("}")
            block.append(inner)
            if depth == 0:
                break
        texts = [inner for inner in block if re.match(r"^\s*text:", inner)]
        if texts and not all(literal.match(text) for text in texts) and not any("textFormat:" in inner for inner in block):
            problems.append(f"{path.relative_to(root.parent.parent.parent.parent)}:{start + 1}: {kind.group(1)} shows outside text without a textFormat")
for problem in problems:
    print(problem)
sys.exit(1 if problems else 0)
