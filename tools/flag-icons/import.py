#!/usr/bin/env python3
"""Imports lipis/flag-icons' 4:3 flags into crates/flaxative-ui/assets/flags/set/ (flag banners, #1528).

Usage (run with `python3 -I`, from anywhere; the checkout is untrusted input):

    python3 -I tools/flag-icons/import.py <flag-icons checkout>/flags/4x3 <repo root>

For every code of crates/flaxative-ui/assets/flags/names.tsv except the bundled subdivisions
(CA-QC, US-MD), it reads `<code lower-case>.svg`, refuses anything but plain vector art (no
script, image, foreignObject, style, text, link, event attribute or external href), minifies it
losslessly (comments, the XML declaration, <metadata> and the whitespace between tags removed;
no geometry or attribute is touched), checks with `rsvg-convert` that the minified file renders
exactly as the original, and writes it gzip-compressed (level 9, no name, mtime 0: the same
bytes every run) as `<CODE>.svgz`.
"""
import gzip
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as ET

SUBDIVISIONS = {"CA-QC", "US-MD"}
FORBIDDEN = {"script", "image", "foreignObject", "style", "text", "a", "feImage"}


def main():
    source, root = sys.argv[1], sys.argv[2]
    names = os.path.join(root, "crates/flaxative-ui/assets/flags/names.tsv")
    out = os.path.join(root, "crates/flaxative-ui/assets/flags/set")
    codes = [
        line.split("\t")[0]
        for line in open(names, encoding="utf-8")
        if line.strip() and not line.startswith("#")
    ]
    codes = [code for code in codes if code not in SUBDIVISIONS]
    os.makedirs(out, exist_ok=True)
    problems = []
    raw_total = gz_total = 0
    for code in codes:
        raw = open(os.path.join(source, code.lower() + ".svg"), "rb").read()
        text = raw.decode("utf-8")
        for element in ET.fromstring(text).iter():
            tag = element.tag.split("}")[-1]
            if tag in FORBIDDEN:
                problems.append(f"{code}: <{tag}>")
            for name, value in element.attrib.items():
                if name.endswith("href") and not value.startswith("#"):
                    problems.append(f"{code}: external href")
                if name.split("}")[-1].startswith("on"):
                    problems.append(f"{code}: {name}")
        small = re.sub(r"<!--.*?-->", "", text, flags=re.S)
        small = re.sub(r"<\?xml[^>]*\?>", "", small)
        small = re.sub(r"<metadata\b.*?</metadata>", "", small, flags=re.S)
        small = re.sub(r">\s+<", "><", small).strip()
        render = lambda svg: subprocess.run(
            ["rsvg-convert", "-h", "96", "-f", "svg"], input=svg, capture_output=True, check=True
        ).stdout
        if render(raw) != render(small.encode()):
            problems.append(f"{code}: the minified file renders differently")
        packed = gzip.compress(small.encode(), compresslevel=9, mtime=0)
        with open(os.path.join(out, code + ".svgz"), "wb") as file:
            file.write(packed)
        raw_total += len(raw)
        gz_total += len(packed)
    print(f"{len(codes)} flags, {raw_total} bytes plain, {gz_total} bytes compressed")
    if problems:
        sys.exit("\n".join(problems))


main()
