#!/usr/bin/env python3
"""Scan a directory of JS bundles for /api/ endpoint string literals (analysis helper)."""
import re, glob, sys

root = sys.argv[1] if len(sys.argv) > 1 else "."
pat = re.compile(r'''["'`](/api/[A-Za-z0-9_/:.{}$~\-]*)["'`]''')
found = set()
for f in glob.glob(root + '/**/*.js', recursive=True):
    try:
        s = open(f, encoding='utf-8', errors='ignore').read()
    except Exception:
        continue
    for m in pat.finditer(s):
        found.add(m.group(1))
for x in sorted(found):
    print(x)
