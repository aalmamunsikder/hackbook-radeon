# Hackbook Radeon

A free macOS graphics driver for the AMD Radeon RX 6000 cards that Apple left out.

> **No real card has run it yet.** It passes its checks against Apple's own code and loads in a virtual Mac. Whether a card gives a picture is what the first testers will find out.

It adds the missing chips to Apple's own Radeon drivers while macOS starts, so apps use Apple's Metal. Nothing in macOS is changed on the drive, and the protections of macOS stay on.

## Cards

| Chip | Cards | State |
|---|---|---|
| Navi 24 | RX 6300, 6400, 6500, 6500 XT, Pro W6300, W6400 | written, needs a tester. No video acceleration yet, two screens at most |
| Navi 22 | RX 6700, 6700 XT, 6750 XT, 6750 GRE 10GB/12GB | written, needs a tester |
| Navi 23 | RX 6650 XT, 6600 LE | written, needs a tester |
| Navi 21 | RX 6950 XT, RX 6900 XT with the number 73AF, Pro V620 | written, needs a tester |

The versions for laptops are in the list too, but the built-in screen is often connected to the graphics of the processor.
Cards that macOS runs by itself (RX 6600, 6600 XT, 6800, 6800 XT, most 6900 XT) only get the board check switched off, so `agdpmod=pikera` isn't needed. With the Mac model MacPro7,1 it stays as it is: Apple's check doesn't know that model.

macOS: only Sequoia so far, checked with 15.8.5. Its installer (15.4.1) has only Apple's display driver, and our changes fit there too. On any other version the driver does nothing.

**RX 7000: in the making.** In a virtual Mac, our own driver starts a made-up RX 7600 and gives macOS its screens: it takes over the picture of the PC's start, sets other sizes, and runs two monitors, which can be pulled out and plugged in again. No real card has run it yet. Metal is separate for now: behind Apple's own forwarding part, our code draws the login screen, windows, a web page and simple 2D and 3D scenes of macOS on the made-up card. It isn't in the driver yet, so there is nothing to test for now.

## Test it

You need a desktop PC that starts macOS Sequoia with OpenCore, and one of these cards. **Put the driver on a USB stick with a copy of your startup files, not on the drive.** Then the way back is to take the stick out.

1. Get **HackbookRadeon.kext** from [Releases](../../releases), and [Lilu](https://github.com/acidanthera/Lilu/releases) 1.7.2 or newer if you don't have it.
2. Add both to `EFI/OC/Kexts` and to `Kernel > Add` in `config.plist`, HackbookRadeon after Lilu.
3. Switch WhateverGreen off, and every other Radeon driver too. If the screen stays black, try once more with WhateverGreen.
4. Take out a false card number (`device-id`) if your files give the card one, and `-radvesa` from the boot arguments.
5. Add the boot argument `-radeondbg`, start, and tell us in a [new issue](../../issues/new/choose) what you saw. A black screen teaches us as much as a desktop does.

If the screen stays black, the boot argument `-radeonoff` starts macOS without the driver, with a plain picture.

The next version of [Hackbook](https://github.com/aalmamunsikder/hackbook) is planned to add the driver by itself for the cards that need it.

## How it works

`kext/driver.cpp` is a plug-in for [Lilu](https://github.com/acidanthera/Lilu). It reads the card's number from the card itself and gives the card to Apple's classes for Navi 21 or Navi 23. Then it changes Apple's drivers in memory:

- `AMDRadeonX6000HWLibs`: rows for the card, start values of the chip, and AMD's firmware for shaders, power and the security processor. For Navi 24 also the longer table of power settings.
- `AMDRadeonX6000`: only for Navi 24, one copy engine and no video.
- `AMDRadeonX6000Framebuffer`: the real chip number. For Navi 24 also two screens, and no switching off of parts of the display.
- `AppleGraphicsDevicePolicy`: the board check.

Each place is compared with what is expected first. If one is different, nothing at all is written in that driver.

Boot arguments: `-radeonoff`, `-radeondbg`, `-radeonbeta`. `radeontrial=0x743f` makes the changes for that card number without a card. What the driver did: `ioreg -r -c HackbookRadeon`. With `-radeondbg` it also keeps a text file, `/var/log/HackbookRadeon.txt`, because macOS can't show the saved messages of a driver that OpenCore adds.

For the RX 7000, macOS lacks the display, power and Metal parts, so that is a driver of its own: `core/` is the part without anything of macOS in it ([how it starts the card and makes a picture](core/README.md)), `mac/` the driver around it, and `bench/` a made-up RX 7600 that QEMU gives to a virtual PC (`vfio-user-pci`). AMD's own Linux driver starts that made-up card as well, and ours is compared with it. Without a boot argument the driver only reads what chip it is. `hbr7000=1` starts the card, `=2` also takes over the picture, `=3` also sets sizes and lights more screens. It needs Lilu, because Apple's screen part is loaded after it ([mac/later.cpp](mac/later.cpp)). `bench forward` is a second made-up card: it stands behind Apple's own forwarding Metal part and writes down what macOS would have a card do.

`shader/` turns Apple's compiled Metal shaders into code for the RX 7000, with LLVM. It also runs that code on the PC, step by step, and compares every number with the same shader on the PC's own processor: `cargo run --release -- compare <file.bc>...`. Apple's shaders aren't here; the tests use small ones of our own.

`metal/` turns what Metal asks for into orders for the card, and it has a made-up card that really carries them out, pixel by pixel. `metal forward <socket> <folder>` does that for a virtual Mac, and AMD's own OpenGL driver in Linux draws on the same made-up card, to check it. WebGL, many games and compressed pictures don't work yet.

## Build it

On Linux. Every tool is fetched into `target/tools` and checked; nothing is installed.

```
kext/get.sh
kext/build.sh target/tools/firmware
kext/zip.py
```

GitHub Actions does the same on every push, so the driver of a release can be compared with the source. `tester/` makes a package that prepares a test stick inside macOS; it's under "Artifacts" of each run.

The check against Apple's code needs the file `SystemKernelExtensions.kc` of your own macOS. It's Apple's and isn't here:

```
kext/test/run.sh <SystemKernelExtensions.kc>
kext/test/installer.sh <BaseSystemKernelExtensions.kc>   # of an installer
RADEON_KC=<SystemKernelExtensions.kc> cargo test --release
```

## Where it comes from

Written from AMD's Linux driver (MIT), AMD's published firmware (unchanged, with its licence), and what Apple's own drivers do. No code of other Radeon drivers for macOS is in it. Please don't send any here: some of them have licences that don't allow it.

Licence: BSD 3-Clause. Part of [Hackbook](https://github.com/aalmamunsikder/hackbook). Not made by or connected to Apple or AMD.
