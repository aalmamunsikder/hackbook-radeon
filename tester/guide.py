#!/usr/bin/env python3
"""Makes target/guide.pdf from guide.html with Google Chrome or Chromium. The paper is small, so that it can be read on a phone."""
import plistlib, shutil, subprocess, sys
from pathlib import Path

here = Path(__file__).resolve().parent
out = here.parent / "target"
version = plistlib.loads((here.parent / "kext/Info.plist").read_bytes())["CFBundleShortVersionString"]
page = (here / "guide.html").read_text().replace("FONT", (here / "Inter.ttf").as_uri()).replace("ICON", (here / "icon.png").as_uri()).replace("VERSION", version)
out.mkdir(exist_ok=True)
(out / "guide.html").write_text(page)
chrome = next((c for c in ("google-chrome", "chromium", "chromium-browser") if shutil.which(c)), None) or sys.exit("Chrome is needed")
subprocess.run([chrome, "--headless", "--no-pdf-header-footer", f"--print-to-pdf={out/'guide.pdf'}", str(out / "guide.html")], check=True, stderr=subprocess.DEVNULL)
