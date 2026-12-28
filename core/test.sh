#!/bin/bash
# Tests `core` on Linux against the made-up card's table.
set -euo pipefail
cd "$(dirname "$0")/.."; mkdir -p target/core
(cd bench && CARGO_TARGET_DIR=../target/bench cargo run -q --release -- table ../target/core/table.bin)
g++ -std=gnu++14 -O1 -g -Wall -Wextra -Werror -fsanitize=address,undefined -fno-sanitize-recover core/chip.cpp core/test.cpp -o target/core/test
exec target/core/test target/core/table.bin
