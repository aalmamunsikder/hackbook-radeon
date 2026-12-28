# The RX 7600's start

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
| Interrupts | The first commands only wait. They come with the picture. |
| Queues for computing | They come with Metal. |
| Switching the 3D part off when it is idle | It needs a list of registers to bring back, which we don't have yet. The power processor never gets leave to do it. |
| The security processor's extra programs | They are for copy protection and for repairing memory errors on servers. |
| The first state for drawing | Hundreds of values that the first real drawing needs. They come with Metal. |
| Picture and video | Steps of their own. |

## What stops the start

- **No values for the board in the card's BIOS.** They hold its voltages. They are never guessed: the start ends before anything is changed.
- **The card still runs from the time before.** After a restart, the card keeps its firmware. AMD's driver then resets the whole card, which also ends the picture. As long as we can't make a picture ourselves, we don't do that. Switch the PC off and on.
- **Less than 256 MB of the card's memory in the PC's sight.**
