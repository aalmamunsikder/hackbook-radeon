#!/bin/bash
# Builds HackbookRadeon7000.kext on Linux, with the tools that kext/get.sh fetches.
set -euo pipefail
cd "$(dirname "$0")/.."
tools=$PWD/target/tools; out=$PWD/target/mac; name=HackbookRadeon7000; id=io.github.gethackbook.radeon7000; version=0.0.1
mkdir -p "$out"; clang=$tools/mac/bin/clang; objects=()
flags=(-target x86_64-apple-macos10.13 -nostdinc -Os -mkernel -fno-builtin -fno-common -msoft-float -fvisibility=hidden
  -fno-stack-protector -fno-asynchronous-unwind-tables -Wall -Wextra -Wno-unused-parameter -Wno-inconsistent-missing-override
  -DKERNEL -DKERNEL_PRIVATE -DDRIVER_PRIVATE -DAPPLE -DNeXT -isystem "$tools/src/MacKernelSDK/Headers")
cxx=(-std=gnu++14 -fapple-kext -fno-exceptions -fno-rtti -fcheck-new -fno-use-cxa-atexit -mllvm -disable-atexit-based-global-dtor-lowering -Werror)
build() { "$clang" "${flags[@]}" "${@:3}" -c "$1" -o "$out/$2.o"; objects+=("$out/$2.o"); }
build core/chip.cpp chip "${cxx[@]}"
build mac/driver.cpp driver "${cxx[@]}"
cat > "$out/info.c" <<C
#include <mach/mach_types.h>
extern kern_return_t _start(kmod_info_t *ki, void *data);
extern kern_return_t _stop(kmod_info_t *ki, void *data);
__attribute__((visibility("default"))) KMOD_EXPLICIT_DECL($id, "$version", _start, _stop)
__private_extern__ kmod_start_func_t *_realmain = 0;
__private_extern__ kmod_stop_func_t *_antimain = 0;
__private_extern__ int _kext_apple_cc = __APPLE_CC__;
C
build "$out/info.c" info
bundle=$out/$name.kext; rm -rf "$bundle"; mkdir -p "$bundle/Contents/MacOS"
"$tools"/mac/bin/x86_64-apple-darwin*-ld -arch x86_64 -kext -platform_version macos 10.13 10.13 \
  "${objects[@]}" -L"$tools/src/MacKernelSDK/Library/universal" -lkmodc++ -lkmod -o "$bundle/Contents/MacOS/$name" 2>&1 | grep -v 'directory not found' || true
"$tools"/mac/bin/x86_64-apple-darwin*-strip -S "$bundle/Contents/MacOS/$name"
sed "s/@name@/$name/g; s/@id@/$id/g; s/@version@/$version/g" mac/Info.plist > "$bundle/Contents/Info.plist"
if "$tools/mac/bin/llvm-nm" -u "$bundle/Contents/MacOS/$name" | grep -E '___cxa_atexit|__Unwind|___gxx|___stack_chk|dyld'; then
  echo "The driver asks for functions that macOS does not have for drivers." >&2; exit 1
fi
ls -l "$bundle/Contents/MacOS/$name"
