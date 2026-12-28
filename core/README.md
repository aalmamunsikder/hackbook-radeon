# The RX 7600: start and picture

`start.cpp` brings a Radeon RX 7600 from the state in which the PC's start leaves it to the first commands: it gives the card AMD's firmware, sets up its way to memory, wakes the power processor, and opens the queues for copying and for drawing. Nothing of macOS is in this folder. The same files run in the driver (`../mac`) and in the tests on Linux.

**No real card has run this yet.** The tests use a made-up RX 7600 (`../bench`). It checks what the driver writes, but it was made from AMD's source code, not from a real card.

## How we know that it is right

AMD's own Linux driver starts the same made-up card, and both are compared:

| | AMD's Linux driver | ours |
|---|---|---|
| firmware pieces and tables | 36 | the same 36, byte for byte, in the same order |
| registers that both write | 426 | 425 of them in the same order |
| their values, one after the other | | the same for 391. The other 35 are addresses and sizes of our own memory, counters, a test word, and settings of the parts below |

`test.sh` runs the whole start, and what happens when something goes wrong: a missing or damaged file, a card that never answers, a card that disappears at 100 different moments. Every wait has an end, and everything that can be checked is checked before the card is changed.

## What we leave out, and why

| Left out | Why |
|---|---|
| Interrupts | The first commands only wait, and the picture works without them. They come with Metal. |
| Queues for computing | They come with Metal. |
| Switching the 3D part off when it is idle | It needs a list of registers to bring back, which we don't have yet. The power processor never gets leave to do it. |
| The security processor's extra programs | They are for copy protection and for repairing memory errors on servers. |
| The first state for drawing | Hundreds of values that the first real drawing needs. They come with Metal. |
| Video | A step of its own. The picture is below. |

## What stops the start

- **No values for the board in the card's BIOS.** They hold its voltages. They are never guessed: the start ends before anything is changed.
- **The card still runs from the time before.** After a restart, the card keeps its firmware. AMD's driver then resets the whole card, which also ends the picture. Ours doesn't do that yet. Switch the PC off and on.
- **Less than 256 MB of the card's memory in the PC's sight.**

## The picture

`picture.cpp` takes over the picture that the PC's start left on a screen, without a dark moment, or makes a new one: up to four screens at once, each with a size of its own. `screen.cpp` reads what a screen says about itself. `look()` changes nothing on the card; if something can't be read, nothing is touched.

AMD's Linux driver lit the same made-up screens, and both logs were compared. What the small processor for the picture is told is the same byte for byte. We do these things differently, on purpose:

| We | Why |
|---|---|
| keep the card's memory at full speed while a picture stands | Linux slows it down between two pictures. That needs exact times, and a mistake shows as flicker. Ours costs more power when the PC is idle |
| give each of the four screens the same share of the buffer, and the strictest limits | then a second screen never changes the first one |
| don't switch off the parts that no screen uses | again a little power, for fewer things that can go wrong |
| send HDMI as a DVI signal | plain colours, which every screen takes. So there is no sound yet |

**The limits:** DisplayPort up to 5.4 GHz on four lanes, HDMI up to 340 MHz (4K at 30 Hz). No USB-C sockets, no passive adapters from DisplayPort to HDMI, no HDR, no picture smaller or larger than the screen's own sizes.

`show.cpp` holds the tests: every size on every kind of socket, two and four screens at once, four kinds of broken screens, a screen that is pulled out, answers that never come, the card gone at 100 different moments. When a size can't be shown, the one before comes back.

A real screen is pickier than a made-up one. How well a cable carries the signal, and whether the times are right for real monitors, only a real card shows.
