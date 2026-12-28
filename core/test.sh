#!/bin/bash
# Tests `core` on Linux against the made-up card (bench). Usage: core/test.sh [folder with AMD's firmware for the RX 7600]
set -euo pipefail
cd "$(dirname "$0")/.."; mkdir -p target/core; firmware=${1:-target/tools/firmware7000}
(cd bench && CARGO_TARGET_DIR=../target/bench cargo build -q --release); bench=target/bench/release/bench
"$bench" table target/core/table.bin
flags=(-std=gnu++14 -O1 -g -Wall -Wextra -Werror -fsanitize=address,undefined -fno-sanitize-recover)
g++ "${flags[@]}" core/chip.cpp core/test.cpp -o target/core/test
target/core/test target/core/table.bin

# The whole start, and what happens when something goes wrong. Each case gets a new card.
g++ "${flags[@]}" core/chip.cpp core/start.cpp core/try.cpp -o target/core/try
one() {
  local log; log=$(mktemp -p target/core)
  "$bench" drive "$log" target/core/try "$firmware" "$@" > "$log.said" 2>&1 && ! grep -q LOST "$log" && echo "good $*" || { echo "BAD $*"; tail -20 "$log.said"; grep LOST "$log" | head -3; }
  rm -f "$log" "$log.said"
}
export -f one; export bench firmware
{
  echo nothing; echo running; echo window; echo bios
  for i in 0 1 2 3 4 5 6 7 8 9; do echo "missing $i"; echo "short $i"; [ $i = 1 ] || echo "damaged $i"; done
  # orders and answers that never come: the loader, the ring, power, the firmware's start, both memory units, the scheduler
  for i in 0x16063 0x16080 0x1649a 0xee82 0x1a706 0x1a6e2 0x292e 0xc040; do echo "stuck $i"; done
  # the card disappears, at 100 different moments
  for i in $(seq 1 22 2200); do echo "gone $i"; done
} | xargs -P "$(nproc)" -I{} bash -c 'one {}' > target/core/cases.txt
grep -v '^good' target/core/cases.txt || true
echo "start: $(grep -c '^good' target/core/cases.txt) of $(grep -cE '^(good|BAD)' target/core/cases.txt) cases good"
! grep -q '^BAD' target/core/cases.txt
