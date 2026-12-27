#!/bin/bash
# Usage: kext/test/run.sh <SystemKernelExtensions.kc of a macOS> [folder with AMD's firmware]
set -euo pipefail
cd "$(dirname "$0")/../.."
out=$PWD/target/kext
cargo run -q --release -- pack "${2:-/lib/firmware/amdgpu}" "$out/firmware" 22 24
cargo run -q --release -- image "$1" "$out/image"
# The names in the list are those of macOS, with a line under them in front; Linux has none.
sed -e 's/^\.private_extern.*//; s/_firmware\([0-9]\)/firmware\1/g; s/__DATA,__firmware/.data/' "$out/firmware/firmware.S" > "$out/firmware/linux.S"
(cd "$out/firmware" && gcc -c linux.S -o ../linux.o)
g++ -std=gnu++17 -O1 -g -no-pie -Wall -Wextra -Wno-unused-parameter -Wno-unused-variable -Wno-missing-field-initializers -Ikext/test -I"$out/firmware" kext/test/test.cpp "$out/linux.o" -o "$out/test"
exec "$out/test" "$out/image"
