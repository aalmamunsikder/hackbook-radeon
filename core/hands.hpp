// The tools that every part of `core` works with: the card's registers, its memory, its BIOS and its power processor.
#pragma once
#include "chip.hpp"

namespace radeon {

struct File {
	const uint8_t *data;
	size_t size;
	uint32_t word(size_t at) const;
	bool has(uint32_t at, uint32_t length) const { return length && at <= size && length <= size - at; }
};
// AMD's firmware files, unchanged.
enum FileName { SecurityFile, PowerFile, CopyFile, FetchFile, DrawFile, ComputeFile, SchedulerFile, QueueFile, WakeFile, KeeperFile, ScreenFile, Files };
const char *name(FileName);

// What the driver around it gives.
struct Host {
	Bus bus;
	void (*bell)(void *card, uint32_t bell, uint64_t value);   // counted in steps of four bytes
	volatile uint8_t *window;      // the card's memory, as far as the PC sees it
	uint64_t windowSize;
	static constexpr size_t Pages = 8;
	volatile uint8_t *pc;          // pages of the PC's memory that the card may use, one after the other for us
	uint64_t pages[Pages];         // where the card finds each of them
	File files[Files];
	uint8_t speed, lanes;          // of the slot: generation 1 to 5, and 1 to 16 lanes
	void (*say)(void *card, const char *what, uint32_t number);   // may be null
};

// Where a register is: from which of its part's bases it is counted, and how far from there.
struct Register {
	uint32_t at;
	uint8_t base;
};

static inline uint32_t low(uint64_t value) { return static_cast<uint32_t>(value); }
static inline uint32_t high(uint64_t value) { return static_cast<uint32_t>(value >> 32); }

class Hands {
protected:
	// `mine`: where this one's part of the card's memory begins.
	Hands(const Chip &chip, const Host &host, uint64_t mine) : chip(chip), host(host), mine(mine) {}

	const Chip &chip;
	const Host &host;
	const uint64_t mine;
	const Part *bus {nullptr}, *memory {nullptr}, *pins {nullptr};
	uint64_t cardStart {0}, cardEnd {0};   // the card's memory in its own addresses
	Answer findCard();             // fills in the values above; changes nothing

	// Registers.
	static constexpr uint32_t MemorySize = 0xde3;
	uint32_t get(uint32_t reg) const;
	void put(uint32_t reg, uint32_t value) const;
	void change(uint32_t reg, uint32_t clear, uint32_t set) const { put(reg, (get(reg) & ~clear) | set); }
	uint32_t at(const Part *part, const Register &place) const { return part->base[place.base] + place.at; }
	Answer waitFor(uint32_t reg, uint32_t mask, uint32_t want, uint32_t milliseconds) const;
	void pause(uint32_t microseconds) const { host.bus.wait(host.bus.card, microseconds); }
	void tell(const char *what, uint32_t number) const { if (host.say) host.say(host.bus.card, what, number); }

	// The card's memory. Places are counted from the beginning of our part of it.
	uint64_t address(uint32_t place) const { return cardStart + mine + place; }
	void fill(uint32_t place, size_t size) const;
	void copy(uint32_t place, const uint8_t *from, size_t size) const;
	void word(uint32_t place, uint32_t value) const { reinterpret_cast<volatile uint32_t *>(host.window + mine)[place / 4] = value; }
	uint32_t word(uint32_t place) const { return reinterpret_cast<volatile uint32_t *>(host.window + mine)[place / 4]; }
	void arrive() const;           // everything the PC wrote is in the card's memory

	// The card's BIOS.
	uint32_t rom(uint32_t place) const;
	uint32_t half(uint32_t place) const;             // two bytes of it
	uint32_t biosTable(uint32_t number) const;       // where one of its tables is, or 0
};

}
