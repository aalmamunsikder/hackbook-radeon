#!/usr/bin/env python3
"""Makes the package for testers: target/tester/Hackbook-Radeon-Test-<version>.zip

Needs the driver (kext/build.sh), and in target/tools/parts the official releases, unpacked:
z1/Lilu.kext (Lilu 1.7.2) and z2/X64/EFI/BOOT/BOOTx64.efi (OpenCore 1.0.8, RELEASE)."""
import plistlib, re, shutil, zipfile
from pathlib import Path

MACOS = "15.8.5"   # the macOS whose own code kext/test/run.sh has checked
SAME = {"Lilu.kext/Contents/MacOS/Lilu": 527456, "BOOTx64.efi": 24576}
NAMES = {
    "73a1": "Radeon Pro V620", "73ae": "Radeon Pro V620", "73a5": "Radeon RX 6950 XT", "73af": "Radeon RX 6900 XT (73AF)",
    "73a2": "Radeon Pro W6900X", "73a3": "Radeon Pro W6800", "73ab": "Radeon Pro W6800X", "73bf": "Radeon RX 6800, 6800 XT or 6900 XT",
    "73df": "Radeon RX 6700, 6700 XT, 6750 XT or 6750 GRE 12GB", "73ef": "Radeon RX 6650 XT", "73e1": "Radeon Pro W6600M", "73e3": "Radeon Pro W6600",
    "73e0": "Radeon RX 6600M", "73ff": "Radeon RX 6600 or 6600 XT", "7421": "Radeon Pro W6500M", "7422": "Radeon Pro W6400",
    "7423": "Radeon Pro W6300", "7424": "Radeon RX 6300", "743f": "Radeon RX 6400, 6500 or 6500 XT",
}
FAMILY = {"21": "RX 6800 family", "22": "RX 6700 family", "23": "RX 6600 family", "24": "RX 6400 family"}

here = Path(__file__).parent
root = here.parent
kext = root / "target/kext/HackbookRadeon.kext"
parts = root / "target/tools/parts"
version = plistlib.loads((kext / "Contents/Info.plist").read_bytes())["CFBundleShortVersionString"]
name = f"Hackbook-Radeon-Test-{version}"
out = root / "target/tester" / name
shutil.rmtree(out.parent, ignore_errors=True)
files = out / "files"
files.mkdir(parents=True)

shutil.copytree(kext, files / kext.name)
shutil.copytree(parts / "z1/Lilu.kext", files / "Lilu.kext")
shutil.copy(parts / "z2/X64/EFI/BOOT/BOOTx64.efi", files)
for path, size in SAME.items():
    assert (files / path).stat().st_size == size, f"{path} is not the official release"
assert (files / "BOOTx64.efi").read_bytes().find(b"OpenCore") > 0

series = re.search(r"static const Card series\[\] \{(.*?)\n\};", (root / "kext/driver.cpp").read_text(), re.S)[1]
cards = re.findall(r"\{0x([0-9a-f]{4}), (\d+), (true|false)\}", series)
assert len(cards) == 40
(files / "cards.txt").write_text("".join(f"{n} {'apple' if own == 'true' else 'ours'} {NAMES.get(n, FAMILY[chip])}\n" for n, chip, own in cards)
    + "73ff-df ours Radeon RX 6750 GRE 10GB\n")   # Navi 22 with the number of a Navi 23
(files / "version.txt").write_text(version + "\n")
(files / "macos.txt").write_text(MACOS + "\n")
shutil.copytree(here / "licences", files / "licences")
shutil.copy(root / "LICENSE", files / "licences/Hackbook Radeon.txt")
shutil.copy(root / "kext/LICENSE-AMD.txt", files / "licences/AMD firmware.txt")
for script in ("1-make-stick.command", "2-make-report.command"):
    shutil.copy(here / script, out)
    (out / script).chmod(0o755)
if (guide := root / "target/guide.pdf").exists():
    shutil.copy(guide, out / "Read me first.pdf")
else:
    print("There is no guide yet: tester/guide.py makes it.")

target = out.parent / f"{name}.zip"
with zipfile.ZipFile(target, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as z:
    for path in sorted(out.rglob("*")):
        if path.is_file():
            z.write(path, path.relative_to(out.parent))
print(target, target.stat().st_size)
