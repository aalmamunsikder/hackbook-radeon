# Our own Radeon driver

Goal: Radeon cards that Apple left out work in macOS, with Apple's own Metal, and with every protection of macOS left on.
Local only for now; not part of Hackbook 1.5.0.

## Order

1. **The whole RX 6000 series** (this driver). Decided by the user on 2026-12-27: finish it end to end before anything else.
2. **RX 7000**: a full driver with its own Metal part. RedNavi (GPL 3) and nullarc work on this; look at them again then.
   **RX 9000**: "RDNA 4 for macOS" is far ahead (1.0 on 2026-12-27, MIT).

We rely on nobody else's driver, and say "better" only where a test shows it.

## State on 2026-12-27: version 0.2.0

**No real card has run it yet.**

| Chip | Cards | What the driver does |
|---|---|---|
| Navi 24 | RX 6300, 6400, 6500, 6500 XT, Pro W6300, W6400, W6500M, laptop versions | the most: firmware, start values, one copy engine, no video, two screens, own table of power settings |
| Navi 22 | RX 6700, 6700 XT, 6750 XT, 6750 GRE 12GB, 6700M, 6800M | firmware and start values; the rest fits |
| Navi 23 | RX 6650 XT, 6650M (XT), 6700S, 6800S, Pro W6600M; also RX 6600 LE and 6750 GRE 10GB (Apple lacks their board versions) | rows in Apple's lists |
| Navi 21 | RX 6950 XT, RX 6900 XT with number 73AF, Pro V620 | rows in Apple's lists |
| Apple's own | RX 6600 (XT), 6800 (XT), most 6900 XT, Pro W6600, W6800, W6800X, W6900X | only the board check |

The board check of `AppleGraphicsDevicePolicy` is switched off by the driver, so `agdpmod=pikera` is not needed. Whether a real
card needs anything else of WhateverGreen is not known.

| Where | Result |
|---|---|
| Apple's own code of Sequoia 15.8.5, run on Linux with the changes in it (`kext/test/run.sh`) | 1538 checks good, for all 40 card numbers. It runs Apple's functions for engines, power table, security start and display |
| The same with one place missing or different, no card, other cards | nothing is changed |
| Virtual Mac, trials | see the table below |

| Trial in the virtual Mac (login window, no panic, a minute after Apple's drivers were loaded) | Library | 3D | Display | Board check |
|---|---|---|---|---|
| 743f RX 6500 XT, with WhateverGreen | ready | ready | ready | done by WhateverGreen |
| 7422 Pro W6400, without it | ready | ready | ready | ready |
| 73df RX 6700 XT, without it | ready | not needed | ready | ready |
| 73ef RX 6650 XT, without it | ready | not needed | not needed | ready |
| 73a5 RX 6950 XT, without it | ready | not needed | not needed | ready |

The virtual Mac has no Radeon: this shows that the changes load without a crash, not that a card works.

Not known: whether a chip starts, gives a picture, and how fast it is. For Navi 24 Metal's idea of the size of a cache line may
be wrong (Navi 23's is used). Only Sequoia; other versions of macOS are left alone.

## How it works

`kext/driver.cpp` is a plug-in for Lilu. It looks for the card itself (PCI number) and gives it to Apple's classes for Navi 23 or
Navi 21. Changes are made in memory only:

- `AMDRadeonX6000HWLibs`: rows for the card, start values (from Linux), AMD's firmware for shaders, power and the security
  processor; for Navi 24 the longer table of power settings.
- `AMDRadeonX6000`: only for Navi 24, one copy engine and no video. **The chip number stays 0x3c**: Apple's Metal has settings only
  for 0x28-0x31 and 0x3c-0x45 and crashes at any other (0.1.0 would have failed there).
- `AMDRadeonX6000Framebuffer`: the real chip number; for Navi 24 two screens and no power gating of the display.
- `AppleGraphicsDevicePolicy`: the board check.

Each place is compared with what is expected first. One difference, and nothing at all is written in that driver.
Two different RX 6000 cards in one PC: only the board check is changed.

Boot arguments: `-radeonoff`, `-radeondbg`, `-radeonbeta`, `radeontrial=0x743f` (no card needed: makes the changes for that card
number and lets macOS load the drivers a minute after the start). What it did: `ioreg -r -c HackbookRadeon`.

## Learned on the way

- The library for these cards is `AMDRadeonX6000HWLibs`, not `AMDRadeonX6810HWLibs`.
- OpenCore leaves out a driver that asks for `___cxa_atexit`, and macOS then starts without it, as if all were well. clang needs
  `-mllvm -disable-atexit-based-global-dtor-lowering`. `build.sh` now stops at such a driver.
- `IOResourceMatch` = `IOBSD` is too late for Lilu (error 6).
- In single-user mode macOS cannot load Apple's drivers from the system collection; hence `askForDrivers`.
- The test stick sometimes stops at "OpenRuntime.efi cannot be found" on its first start and works after a reset. Cause unknown.

## Next steps

1. First real card: any from the table, with a hackintosh on Sequoia. The driver goes on a USB stick, never on the drive; needed
   is a way to start without it. No second Radeon driver at the same time. Poster: `design/posters/7-testers-wanted.png`.
2. Sonoma, Ventura, Monterey and Tahoe: run the checks with their files.
3. Navi 24: video decoding, then display power gating.
4. When the RX 6000 series works on real cards: RX 7000 and RX 9000.

## Rules

- NootRX and NootedRed are not read or used: their licence forbids it since 2026-10-10.
- Sources: AMD's Linux driver (MIT), AMD's firmware (may be passed on unchanged with its licence), Apple's files on the own
  drive. No file of Apple is stored here or passed on.

## The tool

```
cargo run --release -- survey <SystemKernelExtensions.kc>
cargo run --release -- fit <SystemKernelExtensions.kc> /lib/firmware/amdgpu 22
cargo run --release -- firmware /lib/firmware/amdgpu
RADEON_KC=<SystemKernelExtensions.kc> cargo test --release
```

```
kext/build.sh                                      # builds target/kext/HackbookRadeon.kext on Linux
kext/test/run.sh <SystemKernelExtensions.kc>       # runs Apple's code with the changes
kext/vm/                                           # scripts of the virtual Mac; they run in target/vm
```
