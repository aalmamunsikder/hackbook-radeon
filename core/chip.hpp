// What a Radeon says about itself. Nothing of macOS is in `core`: the same files run in the driver and in the tests on Linux.
// Facts from AMD's Linux driver (MIT): amdgpu_discovery.c, discovery.h, soc15_hw_ip.h.
#pragma once
#include <stddef.h>
#include <stdint.h>

namespace radeon {

// How to reach the card. Registers are counted in steps of four bytes, as AMD does.
struct Bus {
	void *card;
	uint32_t (*read)(void *card, uint32_t reg);
	void (*write)(void *card, uint32_t reg, uint32_t value);
	void (*wait)(void *card, uint32_t microseconds);
};

// AMD's numbers for the parts of a chip.
enum class Kind : uint16_t {
	Power = 1, Heat = 3, PowerPins = 4, Clock = 6, Graphics = 11, Video = 12, Memory = 34, MemoryRights = 35, Interrupts = 40,
	HostData = 41, Copy0 = 42, Copy1 = 43, Fabric = 46, SmallCopy = 91, Bus = 108, MemoryChips = 150, Security = 255, Display = 271,
};

struct Version {
	uint8_t major, minor, revision;
	bool operator==(const Version &other) const { return major == other.major && minor == other.minor && revision == other.revision; }
};

struct Part {
	Kind kind;
	uint8_t instance;
	Version version;
	uint8_t bases;
	uint32_t base[8];   // where its registers begin
};

static constexpr size_t TableSize = 10 << 10;
static constexpr uint64_t TableFromEnd = 64 << 10;

// The size of the 3D part.
struct Shape {
	uint32_t engines, arraysPerEngine, pairsPerArray, backendsPerEngine;   // a pair is two compute units
	uint32_t units() const { return engines * arraysPerEngine * pairsPerArray * 2; }
};

enum class Answer {
	Ok, NoCard, NotStarted, NoMemory, NoTable, BadTable, TooManyParts,
	WrongChip, NoWindow, BadFirmware, StillRunning, TooLate, Refused, NoBoard, WrongResult,   // these come from Start
	NoScreen, BadSize,   // and these from Picture
};
const char *text(Answer);

struct Chip {
	static constexpr size_t Most = 96;
	uint32_t memory {0};   // in MB
	size_t count {0};
	Part parts[Most];
	Shape shape {};
	uint8_t table[TableSize];   // as the card gave it. A driver has only 16 KB of stack: make a Chip with `new`.

	// Reads the table that the card keeps near the end of its memory. Apart from the two registers that choose the place in that
	// memory, nothing is written. On any other answer than Ok, `count` is 0.
	Answer read(const Bus &bus);
	// The same for a table that is here already.
	Answer read(const uint8_t *table, size_t size);

	const Part *find(Kind kind, uint8_t instance = 0) const;
	// The family if all parts that our driver has to start are the ones it was written for, else nullptr.
	const char *known() const;
};

}
