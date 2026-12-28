// Tests of `core` on Linux. Usage: core/test.sh
#include "chip.hpp"
#include <cstdio>
#include <cstring>
#include <fstream>
#include <iterator>
#include <map>
#include <vector>
using namespace radeon;

static int good, bad;
static void check(bool right, const char *what) {
	right ? good++ : (bad++, printf("  BAD %s\n", what));
}

// A card of a few registers and the end of its memory.
struct Made {
	std::vector<uint8_t> table;
	std::map<uint32_t, uint32_t> registers {{0xde3, 8192}, {0x16061, 0x80000000}};
	uint64_t place {0};
	int busy {0}, writes {0}, strange {0};
	bool gone {false};
	Bus bus() {
		return {this,
			[](void *card, uint32_t reg) -> uint32_t {
				auto &me = *static_cast<Made *>(card);
				if (me.gone) return 0xffffffff;
				if (reg == 0x16061 && me.busy > 0) return me.busy--, 0;
				if (reg == 1) {
					uint64_t begin = (static_cast<uint64_t>(me.registers[0xde3]) << 20) - TableFromEnd;
					uint32_t word = 0;
					if (me.place >= begin && me.place - begin + 4 <= me.table.size()) memcpy(&word, &me.table[me.place - begin], 4);
					return word;
				}
				return me.registers.count(reg) ? me.registers[reg] : 0;
			},
			[](void *card, uint32_t reg, uint32_t value) {
				auto &me = *static_cast<Made *>(card);
				me.writes++;
				if (reg == 0) me.place = (me.place & ~0x7fffffffull) | (value & 0x7fffffff);
				else if (reg == 6) me.place = (me.place & 0x7fffffff) | static_cast<uint64_t>(value) << 31;
				else me.strange++;
			},
			[](void *, uint32_t) {}};
	}
};

int main(int, char **words) {
	std::ifstream file(words[1], std::ios::binary);
	std::vector<uint8_t> table {std::istreambuf_iterator<char>(file), {}};
	table.resize(TableSize);
	auto &chip = *new Chip;

	Made card;
	card.table = table;
	check(chip.read(card.bus()) == Answer::Ok, "an RX 7600 is read");
	check(chip.memory == 8192, "8 GB");
	check(chip.known() && strstr(chip.known(), "Navi 33"), "it is known as Navi 33");
	check(chip.shape.units() == 32, "32 compute units");
	check(chip.shape.engines * chip.shape.backendsPerEngine * 8 == 64, "64 render outputs");
	check(chip.find(Kind::Graphics) && chip.find(Kind::Graphics)->base[1] == 0xa000, "where the registers of the 3D part begin");
	check(chip.find(Kind::MemoryChips, 3) && !chip.find(Kind::MemoryChips, 4), "four memory controllers");
	check(card.strange == 0, "nothing is written but the place in the memory");
	card.busy = 500;
	check(chip.read(card.bus()) == Answer::Ok, "a card that is still starting is waited for");
	card.busy = 1 << 20;
	check(chip.read(card.bus()) == Answer::NotStarted && !chip.count, "but not for ever");
	card.busy = 0;
	card.writes = 0;
	card.gone = true;
	check(chip.read(card.bus()) == Answer::NoCard && !card.writes, "a card that does not answer gets nothing written");
	card.gone = false;
	card.registers[0xde3] = 0;
	check(chip.read(card.bus()) == Answer::NoMemory, "no memory");
	card.registers[0xde3] = 8192;
	card.table.assign(TableSize, 0);
	check(chip.read(card.bus()) == Answer::NoTable && !chip.known(), "no table");

	// One wrong bit anywhere in the table must be noticed; behind its end nothing counts.
	size_t size = table[10] | table[11] << 8;
	int missed = 0;
	for (size_t bit = 0; bit < size * 8; bit++) {
		auto broken = table;
		broken[bit / 8] ^= 1 << bit % 8;
		if (chip.read(broken.data(), broken.size()) == Answer::Ok && !(bit / 8 >= 4 && bit / 8 < 8)) missed++;
		if (chip.count == 0 && chip.known()) missed++;
	}
	check(!missed, "each wrong bit is noticed");
	// With right sums and wild contents: any answer is fine, reading outside is not (the test runs with the sanitizer).
	uint32_t dice = 1;
	auto roll = [&] { return dice = dice * 1664525 + 1013904223, dice >> 8; };
	auto put = [](std::vector<uint8_t> &to, size_t at, size_t from, size_t length) {
		uint16_t sum = 0;
		for (size_t i = 0; i < length && from + i < to.size(); i++) sum = static_cast<uint16_t>(sum + to[from + i]);
		to[at] = sum & 0xff, to[at + 1] = sum >> 8;
	};
	int answers[8] {};
	for (int round = 0; round < 200000; round++) {
		auto wild = table;
		for (int i = roll() % 6; i >= 0; i--) wild[12 + roll() % (size - 12)] = static_cast<uint8_t>(roll());
		if (roll() % 4 == 0) wild[4] = 2;
		size_t list = wild[12] | wild[13] << 8;
		if (list + 8 < wild.size()) put(wild, 14, list, wild[list + 6] | wild[list + 7] << 8);
		put(wild, 8, 10, size - 10);
		std::vector<uint8_t> exact(wild.begin(), wild.begin() + (roll() % 8 ? size : roll() % size));   // the sanitizer sees its end
		answers[static_cast<int>(chip.read(exact.data(), exact.size()))]++;
	}
	check(answers[0] && answers[static_cast<int>(Answer::BadTable)], "wild tables give both answers");
	delete &chip;
	printf("%s %d ok, %d bad\n", bad ? "NOT GOOD." : "All good.", good, bad);
	return bad != 0;
}
