#!/bin/bash
# Tests `core` on Linux against the made-up card (bench). Usage: core/test.sh [folder with AMD's firmware for the RX 7600]
set -euo pipefail
cd "$(dirname "$0")/.."; mkdir -p target/core; firmware=${1:-target/tools/firmware7000}
(cd bench && CARGO_TARGET_DIR=../target/bench cargo build -q --release); bench=target/bench/release/bench
"$bench" table target/core/table.bin
flags=(-std=gnu++14 -O1 -g -Wall -Wextra -Werror -fsanitize=address,undefined -fno-sanitize-recover)
g++ "${flags[@]}" core/chip.cpp core/screen.cpp core/test.cpp -o target/core/test
target/core/test target/core/table.bin

# The whole start, and what happens when something goes wrong. Each case gets a new card.
g++ "${flags[@]}" core/chip.cpp core/hands.cpp core/start.cpp core/try.cpp -o target/core/try
one() {   # <program> <what to try>...
  local log program=$1; log=$(mktemp -p target/core); shift
  "$bench" drive "$log" "target/core/$program" "$firmware" "$@" > "$log.said" 2>&1 && ! grep -q LOST "$log" && echo "good $*" || { echo "BAD $*"; tail -20 "$log.said"; grep LOST "$log" | head -3; }
  rm -f "$log"*
}
export -f one; export bench firmware
{
  echo nothing; echo running; echo window; echo bios
  for i in 0 1 2 3 4 5 6 7 8 9 10; do echo "missing $i"; echo "short $i"; [ $i = 1 ] || echo "damaged $i"; done
  # orders and answers that never come: the loader, the ring, power, the firmware's start, both memory units, the scheduler
  for i in 0x16063 0x16080 0x1649a 0xee82 0x1a706 0x1a6e2 0x292e 0xc040; do echo "stuck $i"; done
  # the card disappears, at 100 different moments
  for i in $(seq 1 22 2200); do echo "gone $i"; done
} | xargs -P "$(nproc)" -I{} bash -c 'one try {}' > target/core/cases.txt
count() {
  grep -v '^good' target/core/cases.txt || true
  echo "$1: $(grep -c '^good' target/core/cases.txt) of $(grep -cE '^(good|BAD)' target/core/cases.txt) cases good"
  ! grep -q '^BAD' target/core/cases.txt
}
count start

# Pictures: what the made-up screens show is compared with what was painted.
g++ "${flags[@]}" core/chip.cpp core/hands.cpp core/start.cpp core/screen.cpp core/picture.cpp core/show.cpp -o target/core/show
{
  echo "qhd+fhd 1 take 0"; echo "-,qhd 2 take 1"; echo "- 0 elsewhere"
  echo "qhd+fhd,fhd+hd 0 both"; echo "uhd,hd,hd,uhd 0 both"; echo "hd,qhd+hd 0 both"
  for i in 0 1 2; do echo "uhd+qhd+fhd,fhd+hd,hd 0 sizes $i"; done
  # a screen with damaged words about itself, one that never follows the line, one that gets lost, one that does not answer
  for i in 2 3 4 5; do echo "qhd+fhd,fhd+hd 0 flaw $i"; done
  # answers that never come: no small processor, its start, its orders, the clocks, a timing, a line, the side line, the reader, the BIOS, the plug
  for i in 0x358a 0x36a3 0x3697 0x16274 0x5001 0x5551 0x5414 0x5412 0x3ae0 0x168e5 0x53d4; do echo "qhd 0 stuck $i"; done
  # the card disappears, at 100 different moments
  for i in $(seq 1 3 300); do echo "qhd+fhd 0 gone $i"; done
} | xargs -P "$(nproc)" -I{} bash -c 'set -- {}; export SCREENS=$1; [ $2 = 0 ] || export LIT=$2; shift 2; one show "$@"' > target/core/cases.txt
count pictures
