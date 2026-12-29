#!/bin/bash
# Builds HackbookRadeon.kext on Linux. Usage: kext/build.sh [folder with AMD's firmware]
# Needs clang and Apple's linker (`clang ld64_osx-64 cctools_osx-64` from conda-forge) in target/tools/mac,
# and MacKernelSDK and Lilu (sources) in target/tools/src. Nothing of this is installed on the system.
set -euo pipefail
cd "$(dirname "$0")/.."
tools=$PWD/target/tools; out=$PWD/target/kext; name=HackbookRadeon; version=0.2.2
cargo run -q --release -- pack "${1:-/lib/firmware/amdgpu}" "$out/firmware" 22 24
flags=(-target x86_64-apple-macos11.0 -nostdinc -Os -mkernel -fno-builtin -fno-common -msoft-float -fvisibility=hidden
  -fno-stack-protector -fno-asynchronous-unwind-tables -Wall -Wextra -Wno-unused-parameter -Wno-inconsistent-missing-override
  -DKERNEL -DKERNEL_PRIVATE -DDRIVER_PRIVATE -DAPPLE -DNeXT -DPRODUCT_NAME=$name -DMODULE_VERSION=$version
  -DLILU_KEXTPATCH_SUPPORT -isystem "$tools/src/MacKernelSDK/Headers" -isystem "$tools/src/Lilu/Lilu" -I"$out/firmware")
clang=$tools/mac/bin/clang; objects=()
build() { "$clang" "${flags[@]}" "${@:3}" -c "$1" -o "$out/$2.o"; objects+=("$out/$2.o"); }
cxx=(-std=gnu++14 -fapple-kext -fno-exceptions -fno-rtti -fcheck-new -fno-use-cxa-atexit -mllvm -disable-atexit-based-global-dtor-lowering)
build kext/driver.cpp driver "${cxx[@]}" -Werror
build "$tools/src/Lilu/Lilu/Library/plugin_start.cpp" start "${cxx[@]}" -DLILU_CUSTOM_IOKIT_INIT
(cd "$out/firmware" && "$clang" -target x86_64-apple-macos11.0 -c firmware.S -o "$out/firmware.o"); objects+=("$out/firmware.o")
cat > "$out/info.c" <<C
#include <mach/mach_types.h>
extern kern_return_t _start(kmod_info_t *ki, void *data);
extern kern_return_t _stop(kmod_info_t *ki, void *data);
extern kern_return_t ${name}_kern_start(kmod_info_t *, void *);
extern kern_return_t ${name}_kern_stop(kmod_info_t *, void *);
__attribute__((visibility("default"))) KMOD_EXPLICIT_DECL(io.github.gethackbook.radeon, "$version", _start, _stop)
__private_extern__ kmod_start_func_t *_realmain = ${name}_kern_start;
__private_extern__ kmod_stop_func_t *_antimain = ${name}_kern_stop;
__private_extern__ int _kext_apple_cc = __APPLE_CC__;
C
build "$out/info.c" info
bundle=$out/$name.kext; rm -rf "$bundle"; mkdir -p "$bundle/Contents/MacOS"
"$tools"/mac/bin/x86_64-apple-darwin*-ld -arch x86_64 -kext -platform_version macos 11.0 11.0 \
  "${objects[@]}" -L"$tools/src/MacKernelSDK/Library/universal" -lkmodc++ -lkmod -o "$bundle/Contents/MacOS/$name"
"$tools"/mac/bin/x86_64-apple-darwin*-strip -S "$bundle/Contents/MacOS/$name"
cp kext/Info.plist "$bundle/Contents/"; mkdir -p "$bundle/Contents/Resources"; cp LICENSE kext/LICENSE-AMD.txt "$bundle/Contents/Resources/"
# macOS has none of these for drivers. OpenCore leaves out a driver that asks for one, and says so only in its log.
if "$tools/mac/bin/llvm-nm" -u "$bundle/Contents/MacOS/$name" | grep -E '___cxa_atexit|__Unwind|___gxx|___stack_chk|dyld'; then
  echo "The driver asks for functions that macOS does not have for drivers." >&2; exit 1
fi
ls -l "$bundle/Contents/MacOS/$name"
