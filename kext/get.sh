#!/bin/bash
# Gets everything the build needs into target/tools, each file checked. Nothing is installed on the system.
# Needs curl, git, unzip and conda (or micromamba). Then: kext/build.sh target/tools/firmware && tester/pack.py
set -euo pipefail
cd "$(dirname "$0")/.."
tools=$PWD/target/tools; mkdir -p "$tools"/{src,firmware,parts,dl}
conda=${CONDA_EXE:-$(command -v micromamba || command -v conda || echo "${CONDA:-}/bin/conda")}
[ -d "$tools/mac" ] || "$conda" create -q -y -p "$tools/mac" --file kext/tools.lock
source_() { [ -d "$tools/src/$1" ] || git clone -q "https://github.com/acidanthera/$1.git" "$tools/src/$1"; git -C "$tools/src/$1" -c advice.detachedHead=false checkout -q "$2"; }
source_ Lilu 05001c3997eb2d7f342ebf006068702732710e37
source_ MacKernelSDK 3f750085caa17ec3a7880f11c11bf4f48cd6a164
# AMD's firmware, unchanged: for the RX 6000, and for the RX 7600
mkdir -p "$tools/firmware7000"
firmware() { while read -r sum name; do
  [ -f "$1/$name" ] || curl -fsSL --retry 3 -o "$1/$name" "https://gitlab.com/kernel-firmware/linux-firmware/-/raw/217ca6e4deac7617b421ec62bbb43c5c8a520a59/amdgpu/$name"
  echo "$sum  $1/$name" | sha256sum -c --quiet
done; }
firmware "$tools/firmware" < kext/firmware.sums
firmware "$tools/firmware7000" < mac/firmware.sums
# official releases that go into the testers' package
release() { [ -f "$tools/dl/$2" ] || curl -fsSL --retry 3 -o "$tools/dl/$2" "$1/$2"; echo "$3  $tools/dl/$2" | sha256sum -c --quiet; }
release https://github.com/acidanthera/Lilu/releases/download/1.7.2 Lilu-1.7.2-RELEASE.zip 53967d7dcfaab01023a33df2e969a89522f13d6654a6a56ac4711b62dabf3ab8
release https://github.com/acidanthera/OpenCorePkg/releases/download/1.0.8 OpenCore-1.0.8-RELEASE.zip 2011e8b7216ecb2645d97ea710df965947edd406846e92050b9bc4190be6d27b
unzip -qo "$tools/dl/Lilu-1.7.2-RELEASE.zip" 'Lilu.kext/*' -d "$tools/parts/z1"
unzip -qo "$tools/dl/OpenCore-1.0.8-RELEASE.zip" 'X64/EFI/BOOT/BOOTx64.efi' -d "$tools/parts/z2"
echo "Everything is in target/tools."
