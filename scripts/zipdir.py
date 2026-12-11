#!/usr/bin/env python3
"""zipdir.py <out.zip> <dir> <entry>: zips <dir>/<entry> keeping unix permissions (the .app needs its executable bit)."""
import os, sys, zipfile
out, base, entry = sys.argv[1:4]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for dp, dn, fn in os.walk(os.path.join(base, entry)):
        for n in sorted(dn) + sorted(fn):
            p = os.path.join(dp, n)
            rel = os.path.relpath(p, base)
            info = zipfile.ZipInfo(rel + ("/" if os.path.isdir(p) else ""))
            info.external_attr = (os.stat(p).st_mode & 0xFFFF) << 16
            info.compress_type = zipfile.ZIP_DEFLATED
            if os.path.isdir(p):
                z.writestr(info, b"")
            else:
                z.writestr(info, open(p, "rb").read())
