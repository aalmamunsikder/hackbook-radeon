#include "chip.hpp"

namespace radeon {

// Registers with a fixed place, in steps of four bytes.
static constexpr uint32_t MemoryPlace = 0x0, MemoryPlaceHigh = 0x6, MemoryData = 0x1;
static constexpr uint32_t MemorySize = 0xde3;        // in MB
static constexpr uint32_t SecurityMessage = 0x16061;  // the highest bit: the card's own start is done
static constexpr uint32_t Gone = 0xffffffff;          // what the bus reads if nobody answers

const char *text(Answer answer) {
	switch (answer) {
		case Answer::Ok: return "ok";
		case Answer::NoCard: return "the card does not answer";
		case Answer::NotStarted: return "the card's own start did not finish";
		case Answer::NoMemory: return "the card reports no memory";
		case Answer::NoTable: return "the card has no table of its parts";
		case Answer::BadTable: return "the table of its parts is damaged";
		case Answer::TooManyParts: return "the table has more parts than expected";
		case Answer::WrongChip: return "not a chip that this driver can start";
		case Answer::NoWindow: return "the PC sees too little of the card's memory";
		case Answer::BadFirmware: return "a firmware file is missing or damaged";
		case Answer::StillRunning: return "the card still runs from the time before: switch the PC off and on";
		case Answer::TooLate: return "the card did not answer in time";
		case Answer::Refused: return "the card refused an order";
		case Answer::NoBoard: return "the card's BIOS has no values for its board";
		case Answer::WrongResult: return "the card did the order, but the result is wrong";
		case Answer::NoScreen: return "no screen answers there";
		case Answer::BadSize: return "this size can't be sent to this screen";
	}
	return "?";
}

// The table, with every step checked: a damaged one must never lead outside.
struct Bytes {
	const uint8_t *at;
	size_t size;
	bool has(size_t place, size_t length) const { return place <= size && length <= size - place; }
	uint32_t get(size_t place, size_t length) const {
		uint32_t value = 0;
		for (size_t i = 0; i < length; i++) value |= static_cast<uint32_t>(at[place + i]) << (8 * i);
		return value;
	}
	uint16_t sum(size_t place, size_t length) const {
		uint16_t sum = 0;
		for (size_t i = 0; i < length; i++) sum = static_cast<uint16_t>(sum + at[place + i]);
		return sum;
	}
};

static Answer readParts(const Bytes &table, size_t list, uint16_t sum, Chip &chip) {
	static constexpr size_t Head = 80, Dies = 14;
	if (!table.has(list, Head) || table.get(list, 4) != 0x53445049) return Answer::BadTable;   // "IPDS"
	auto version = table.get(list + 4, 2), size = table.get(list + 6, 2), dies = table.get(list + 12, 2);
	if (size < Head || !table.has(list, size) || table.sum(list, size) != sum || dies > 16 || version > 4) return Answer::BadTable;
	size_t width = version == 4 && table.get(list + 78, 1) & 1 ? 8 : 4;
	for (size_t die = 0; die < dies; die++) {
		size_t at = table.get(list + Dies + die * 4 + 2, 2);   // counted from the start of everything
		if (!table.has(at, 4)) return Answer::BadTable;
		auto count = table.get(at + 2, 2);
		at += 4;
		for (uint32_t i = 0; i < count; i++) {
			if (!table.has(at, 8)) return Answer::BadTable;
			size_t bases = table.get(at + 3, 1);
			if (!table.has(at + 8, bases * width)) return Answer::BadTable;
			if (chip.count == Chip::Most) return Answer::TooManyParts;
			auto &part = chip.parts[chip.count++];
			part = {};
			part.kind = static_cast<Kind>(table.get(at, 2));
			part.instance = table.at[at + 2];
			part.version = {table.at[at + 4], table.at[at + 5], table.at[at + 6]};
			for (size_t base = 0; base < bases && base < 8; base++) part.base[part.bases++] = table.get(at + 8 + base * width, 4);
			at += 8 + bases * width;
		}
	}
	return chip.count ? Answer::Ok : Answer::BadTable;
}

static Answer readShape(const Bytes &table, size_t list, uint16_t sum, Shape &shape) {
	if (!table.has(list, 12) || table.get(list, 4) != 0x4347) return Answer::BadTable;   // "GC"
	auto major = table.get(list + 4, 2), size = table.get(list + 8, 4);
	if (!table.has(list, size) || table.sum(list, size) != sum) return Answer::BadTable;
	// Version 1 is that of the Radeon RX, version 2 that of the cards for computing.
	if (major != 1 || size < 12 + 19 * 4) return Answer::BadTable;
	auto word = [&](size_t index) { return table.get(list + 12 + index * 4, 4); };
	shape = {word(0), word(16), word(1) + word(2), word(3)};
	return Answer::Ok;
}

Answer Chip::read(const uint8_t *bytes, size_t length) {
	count = 0;
	shape = {};
	Bytes table {bytes, length};
	if (!table.has(0, 12) || table.get(0, 4) != 0x28211407) return Answer::NoTable;
	auto major = table.get(4, 2), sum = table.get(8, 2), size = table.get(10, 2);
	if (size < 12 || !table.has(0, size) || table.sum(10, size - 10) != sum || major > 2) return Answer::BadTable;
	table.size = size;
	size_t lists = major == 2 ? 16 : 12, known = major == 2 ? table.has(12, 2) ? table.get(12, 2) : 0 : 6;
	if (known < 2 || !table.has(lists, 16)) return Answer::BadTable;
	auto answer = readParts(table, table.get(lists, 2), static_cast<uint16_t>(table.get(lists + 2, 2)), *this);
	if (answer == Answer::Ok && table.get(lists + 8, 2))
		answer = readShape(table, table.get(lists + 8, 2), static_cast<uint16_t>(table.get(lists + 10, 2)), shape);
	if (answer != Answer::Ok) {
		count = 0;
		shape = {};
	}
	return answer;
}

Answer Chip::read(const Bus &bus) {
	count = 0;
	memory = bus.read(bus.card, MemorySize);
	if (memory == Gone) {
		memory = 0;
		return Answer::NoCard;
	}
	// The card starts by itself when it gets power. That is long done when macOS looks, except for a card that was just plugged in.
	int tries = 2000;
	while (!(bus.read(bus.card, SecurityMessage) & 0x80000000)) {
		if (!--tries) return Answer::NotStarted;
		bus.wait(bus.card, 1000);
	}
	memory = bus.read(bus.card, MemorySize);
	if (memory == Gone) {
		memory = 0;
		return Answer::NoCard;
	}
	if (!memory) return Answer::NoMemory;
	uint64_t place = (static_cast<uint64_t>(memory) << 20) - TableFromEnd;
	for (size_t i = 0; i < TableSize; i += 4) {
		bus.write(bus.card, MemoryPlace, static_cast<uint32_t>(place + i) | 0x80000000);
		bus.write(bus.card, MemoryPlaceHigh, static_cast<uint32_t>((place + i) >> 31));
		auto word = bus.read(bus.card, MemoryData);
		for (size_t byte = 0; byte < 4; byte++) table[i + byte] = static_cast<uint8_t>(word >> (8 * byte));
	}
	return read(table, TableSize);
}

const Part *Chip::find(Kind kind, uint8_t instance) const {
	for (size_t i = 0; i < count; i++)
		if (parts[i].kind == kind && parts[i].instance == instance) return &parts[i];
	return nullptr;
}

const char *Chip::known() const {
	struct Family {
		const char *name;
		Version graphics, security, power, display, copy;
	};
	static const Family families[] {
		{"Navi 33 (RX 7600 family)", {11, 0, 2}, {13, 0, 7}, {13, 0, 7}, {3, 2, 1}, {6, 0, 2}},
	};
	auto is = [&](Kind kind, const Version &version) {
		auto part = find(kind);
		return part && part->version == version;
	};
	for (auto &family : families)
		if (is(Kind::Graphics, family.graphics) && is(Kind::Security, family.security) && is(Kind::Power, family.power) &&
			is(Kind::Display, family.display) && is(Kind::Copy0, family.copy)) return family.name;
	return nullptr;
}

}
