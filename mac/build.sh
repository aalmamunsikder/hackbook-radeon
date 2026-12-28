#!/bin/bash
# Builds HackbookRadeon7000.kext on Linux, with the tools and AMD's firmware that kext/get.sh fetches.
set -euo pipefail
cd "$(dirname "$0")/.."
tools=$PWD/target/tools; out=$PWD/target/mac; name=HackbookRadeon7000; id=io.github.gethackbook.radeon7000; version=0.0.3
mkdir -p "$out"; clang=$tools/mac/bin/clang; objects=()
flags=(-target x86_64-apple-macos10.13 -nostdinc -Os -mkernel -fno-builtin -fno-common -msoft-float -fvisibility=hidden
  -fno-stack-protector -fno-asynchronous-unwind-tables -Wall -Wextra -Wno-unused-parameter -Wno-inconsistent-missing-override
  -DKERNEL -DKERNEL_PRIVATE -DDRIVER_PRIVATE -DAPPLE -DNeXT -isystem "$tools/src/MacKernelSDK/Headers")
cxx=(-std=gnu++14 -fapple-kext -fno-exceptions -fno-rtti -fcheck-new -fno-use-cxa-atexit -fno-sized-deallocation -mllvm -disable-atexit-based-global-dtor-lowering -Werror)
build() { "$clang" "${flags[@]}" "${@:3}" -c "$1" -o "$out/$2.o"; objects+=("$out/$2.o"); }
build core/chip.cpp chip "${cxx[@]}"
build core/hands.cpp hands "${cxx[@]}"
build core/start.cpp start "${cxx[@]}"
build core/screen.cpp screen "${cxx[@]}"
build core/picture.cpp picture "${cxx[@]}"
build mac/driver.cpp driver "${cxx[@]}"
build mac/screen.cpp display "${cxx[@]}"
lilu=(-DPRODUCT_NAME=$name -DMODULE_VERSION=$version -DLILU_KEXTPATCH_SUPPORT -DLILU_CUSTOM_IOKIT_INIT -isystem "$tools/src/Lilu/Lilu")
build mac/later.cpp later "${cxx[@]}" "${lilu[@]}"
build "$tools/src/Lilu/Lilu/Library/plugin_start.cpp" plugin "${cxx[@]}" "${lilu[@]}"
# Placeholders for what screen.cpp uses of Apple's screen part; see mac/later.cpp
{
  echo '.text'; echo '.globl _laterNever'; echo '.private_extern _laterNever'; echo '_laterNever:'
  "$tools/mac/bin/llvm-nm" -u "$out/display.o" "$out/driver.o" | grep -oE '__ZNK?13IOFramebuffer[A-Za-z0-9_]+' | sort -u | grep -vE 'C2E|D2E|gMetaClass' |
    while read -r symbol; do echo ".globl $symbol"; echo ".private_extern $symbol"; echo "$symbol:"; done
  echo 'ud2'
  for pair in __ZN13IOFramebufferC2EPK11OSMetaClass:_laterBegin __ZN13IOFramebufferD2Ev:_laterEnd; do
    echo ".globl ${pair%:*}"; echo ".private_extern ${pair%:*}"; echo "${pair%:*}: jmpq *${pair#*:}(%rip)"
  done
  echo '.data'; echo '.p2align 4'
  for symbol in _laterBegin _laterEnd _laterBase; do echo ".globl $symbol"; echo ".private_extern $symbol"; done
  echo '_laterBegin: .quad 0'; echo '_laterEnd: .quad 0'
  echo '.globl __ZTV13IOFramebuffer'; echo '.private_extern __ZTV13IOFramebuffer'
  echo '_laterBase:'; echo '__ZTV13IOFramebuffer: .space 8 * 1024'
  echo '.section __TEXT,__const'; echo '.globl _laterBaseSize'; echo '.private_extern _laterBaseSize'; echo '.p2align 2'; echo '_laterBaseSize: .long 1024'
} > "$out/apple.S"
"$clang" -target x86_64-apple-macos10.13 -c "$out/apple.S" -o "$out/apple.o"; objects+=("$out/apple.o")
# AMD's firmware, one file after the other, in the order of FileName in core/hands.hpp
{
  echo '.section __TEXT,__const'
  for symbol in Begin Places; do echo ".globl _firmware$symbol"; echo ".private_extern _firmware$symbol"; done
  echo '.p2align 4'; echo '_firmwareBegin:'; places=0; at=0
  for file in psp_13_0_7_sos smu_13_0_7 sdma_6_0_2 gc_11_0_2_pfp gc_11_0_2_me gc_11_0_2_mec gc_11_0_2_mes_2 gc_11_0_2_mes1 gc_11_0_2_imu gc_11_0_2_rlc dcn_3_2_1_dmcub; do
    echo ".incbin \"$tools/firmware7000/$file.bin\""
    at=$((at + $(stat -c %s "$tools/firmware7000/$file.bin"))); places="$places, $at"
  done
  echo '.p2align 2'; echo '_firmwarePlaces:'; echo ".long $places"
} > "$out/firmware.S"
"$clang" -target x86_64-apple-macos10.13 -c "$out/firmware.S" -o "$out/firmware.o"; objects+=("$out/firmware.o")
cat > "$out/info.c" <<C
#include <mach/mach_types.h>
extern kern_return_t _start(kmod_info_t *ki, void *data);
extern kern_return_t _stop(kmod_info_t *ki, void *data);
__attribute__((visibility("default"))) KMOD_EXPLICIT_DECL($id, "$version", _start, _stop)
extern kern_return_t ${name}_kern_start(kmod_info_t *, void *);
extern kern_return_t ${name}_kern_stop(kmod_info_t *, void *);
__private_extern__ kmod_start_func_t *_realmain = ${name}_kern_start;
__private_extern__ kmod_stop_func_t *_antimain = ${name}_kern_stop;
__private_extern__ int _kext_apple_cc = __APPLE_CC__;
C
build "$out/info.c" info
bundle=$out/$name.kext; rm -rf "$bundle"; mkdir -p "$bundle/Contents/MacOS"
"$tools"/mac/bin/x86_64-apple-darwin*-ld -arch x86_64 -kext -platform_version macos 10.13 10.13 \
  "${objects[@]}" -L"$tools/src/MacKernelSDK/Library/universal" -lkmodc++ -lkmod -o "$bundle/Contents/MacOS/$name" 2>&1 | grep -v 'directory not found' || true
"$tools"/mac/bin/x86_64-apple-darwin*-strip -S "$bundle/Contents/MacOS/$name"
sed "s/@name@/$name/g; s/@id@/$id/g; s/@version@/$version/g" mac/Info.plist > "$bundle/Contents/Info.plist"
mkdir "$bundle/Contents/Resources"; cp kext/LICENSE-AMD.txt "$bundle/Contents/Resources/"
if "$tools/mac/bin/llvm-nm" -u "$bundle/Contents/MacOS/$name" | grep -E '___cxa_atexit|__Unwind|___gxx|___stack_chk|dyld|IOFramebuffer|section\$'; then
  echo "The driver asks for functions that macOS does not have for drivers." >&2; exit 1
fi
ls -l "$bundle/Contents/MacOS/$name"
