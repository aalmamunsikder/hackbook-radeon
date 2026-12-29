#!/usr/bin/env python3
"""Packs the driver for a release: target/kext/HackbookRadeon-<version>-RELEASE.zip, with HackbookRadeon.kext and nothing else.

Needs the driver (kext/build.sh). The same driver always gives the same file."""
import plistlib, zipfile
from pathlib import Path

folder = Path(__file__).parent.parent / "target/kext"
kext = folder / "HackbookRadeon.kext"
version = plistlib.loads((kext / "Contents/Info.plist").read_bytes())["CFBundleShortVersionString"]
for old in folder.glob("*.zip"):
    old.unlink()
target = folder / f"HackbookRadeon-{version}-RELEASE.zip"
with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for path in sorted(p for p in kext.rglob("*") if p.is_file()):
        entry = zipfile.ZipInfo(path.relative_to(folder).as_posix(), (2026, 1, 1, 0, 0, 0))
        entry.compress_type = zipfile.ZIP_DEFLATED
        entry.create_system = 3
        entry.external_attr = (0o755 if path.parent.name == "MacOS" else 0o644) << 16
        z.writestr(entry, path.read_bytes())
print(target, target.stat().st_size)
