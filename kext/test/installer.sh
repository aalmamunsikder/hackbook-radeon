#!/bin/bash
# Usage: kext/test/installer.sh <BaseSystemKernelExtensions.kc of an installer or of macOS Recovery>. After kext/test/run.sh.
set -euo pipefail
cd "$(dirname "$0")/../.."
out=$PWD/target/kext
cargo run -q --release -- image "$1" "$out/installer" com.apple.kext.AMDRadeonX6000Framebuffer
g++ -std=gnu++17 -O1 -g -no-pie -Wall -Wextra -Wno-unused-parameter -Wno-unused-variable -Wno-unused-function -Wno-missing-field-initializers -Ikext/test -I"$out/firmware" kext/test/installer.cpp "$out/linux.o" -o "$out/test-installer"
exec "$out/test-installer" "$out/installer"
