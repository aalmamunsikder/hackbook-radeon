#include "hands.hpp"

namespace radeon {

static constexpr uint32_t Flush = 0x1fc00, Window = 0x40000;
static constexpr Register FarIndex {0, 1}, FarData {1, 1}, RomStart {0xcc23, 5}, RomIndex {0xe4, 0}, RomData {0xe5, 0}, MemoryStart {0x86c, 0};

const char *name(FileName file) {
	static const char *const names[] {"psp_13_0_7_sos.bin", "smu_13_0_7.bin", "sdma_6_0_2.bin", "gc_11_0_2_pfp.bin", "gc_11_0_2_me.bin", "gc_11_0_2_mec.bin",
		"gc_11_0_2_mes_2.bin", "gc_11_0_2_mes1.bin", "gc_11_0_2_imu.bin", "gc_11_0_2_rlc.bin", "dcn_3_2_1_dmcub.bin"};
	return file < Files ? names[file] : "?";
}

// A word of a firmware file. Outside of the file there are zeros.
uint32_t File::word(size_t at) const {
	if (!data || at > size || size - at < 4) return 0;
	return static_cast<uint32_t>(data[at]) | static_cast<uint32_t>(data[at + 1]) << 8 | static_cast<uint32_t>(data[at + 2]) << 16 | static_cast<uint32_t>(data[at + 3]) << 24;
}

Answer Hands::findCard() {
	bus = chip.find(Kind::Bus), memory = chip.find(Kind::Memory), pins = chip.find(Kind::PowerPins);
	if (!bus || bus->bases < 6 || !memory || !memory->bases || !pins || !pins->bases) return Answer::BadTable;
	if (get(MemorySize) == 0xffffffff) return Answer::NoCard;
	cardStart = static_cast<uint64_t>(get(at(memory, MemoryStart)) & 0xffffff) << 24;
	cardEnd = (static_cast<uint64_t>(get(at(memory, MemoryStart) + 1) & 0xffffff) << 24) + 0xffffff;
	return cardEnd <= cardStart || cardEnd - cardStart + 1 < static_cast<uint64_t>(chip.memory) << 20 ? Answer::NoMemory : Answer::Ok;
}

// ---- Registers ----

uint32_t Hands::get(uint32_t reg) const {
	if (reg < Window) return host.bus.read(host.bus.card, reg);
	put(at(bus, FarIndex), reg * 4);
	get(at(bus, FarIndex));
	return get(at(bus, FarData));
}

void Hands::put(uint32_t reg, uint32_t value) const {
	if (reg < Window) return host.bus.write(host.bus.card, reg, value);
	put(at(bus, FarIndex), reg * 4);
	get(at(bus, FarIndex));
	put(at(bus, FarData), value);
}

Answer Hands::waitFor(uint32_t reg, uint32_t mask, uint32_t want, uint32_t milliseconds) const {
	for (uint32_t i = 0; i < 100 + milliseconds; i++) {
		auto value = get(reg);
		if (value == 0xffffffff && get(MemorySize) == 0xffffffff) return Answer::NoCard;
		if ((value & mask) == want) return Answer::Ok;
		pause(i < 100 ? 10 : 1000);
	}
	return Answer::TooLate;
}

// ---- The card's memory ----

void Hands::fill(uint32_t place, size_t size) const {
	for (size_t i = 0; i < size; i += 4) word(place + static_cast<uint32_t>(i), 0);
}

void Hands::copy(uint32_t place, const uint8_t *from, size_t size) const {
	File file {from, size};
	for (size_t i = 0; i + 4 <= size; i += 4) word(place + static_cast<uint32_t>(i), file.word(i));
	if (size % 4) {
		uint32_t rest = 0;
		for (size_t i = 0; i < size % 4; i++) rest |= static_cast<uint32_t>(from[size - size % 4 + i]) << (8 * i);
		word(place + static_cast<uint32_t>(size & ~static_cast<size_t>(3)), rest);
	}
}

void Hands::arrive() const {
	__sync_synchronize();
	put(Flush, 0);
	get(Flush);
}

// ---- The card's BIOS ----

uint32_t Hands::rom(uint32_t place) const {
	put(at(pins, RomIndex), (get(at(bus, RomStart)) & 0x7f) + place);
	return get(at(pins, RomData));
}

uint32_t Hands::half(uint32_t place) const { return rom(place & ~3u) >> (place & 2) * 8 & 0xffff; }

uint32_t Hands::biosTable(uint32_t number) const {
	if (half(0) != 0xaa55) return 0;
	auto head = half(0x48);
	if (head & 1 || (half(head + 4) | half(head + 6) << 16) != 0x4d4f5441) return 0;   // "ATOM"
	auto tables = half(head + 32);
	if (!tables || tables & 1 || half(tables) < 4 + 2 * number + 2) return 0;
	auto table = half(tables + 4 + 2 * number);
	return table & 1 ? 0 : table;
}

}
