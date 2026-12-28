#include "screen.hpp"

namespace radeon {

// Sizes that screens name by a number only: the lists of VESA (old and "standard" sizes) and of televisions (CTA-861).
static constexpr struct { uint8_t place, bit; Size size; } Old[] {
	{35, 0x20, {25175, {640, 16, 96, 48}, {480, 10, 2, 33}, {false, false}}},
	{35, 0x01, {40000, {800, 40, 128, 88}, {600, 1, 4, 23}, {true, true}}},
	{36, 0x08, {65000, {1024, 24, 136, 160}, {768, 3, 6, 29}, {false, false}}},
};
static constexpr Size Standard[] {
	{74250, {1280, 110, 40, 220}, {720, 5, 5, 20}, {true, true}}, {83500, {1280, 72, 128, 200}, {800, 3, 6, 22}, {false, true}},
	{108000, {1280, 48, 112, 248}, {1024, 1, 3, 38}, {true, true}}, {106500, {1440, 80, 152, 232}, {900, 3, 6, 25}, {false, true}},
	{108000, {1600, 24, 80, 96}, {900, 1, 3, 96}, {true, true}}, {162000, {1600, 64, 192, 304}, {1200, 1, 3, 46}, {true, true}},
	{146250, {1680, 104, 176, 280}, {1050, 3, 6, 30}, {false, true}}, {148500, {1920, 88, 44, 148}, {1080, 4, 5, 36}, {true, true}},
};
static constexpr struct { uint8_t number; Size size; } Television[] {
	{4, {74250, {1280, 110, 40, 220}, {720, 5, 5, 20}, {true, true}}}, {19, {74250, {1280, 440, 40, 220}, {720, 5, 5, 20}, {true, true}}},
	{16, {148500, {1920, 88, 44, 148}, {1080, 4, 5, 36}, {true, true}}}, {31, {148500, {1920, 528, 44, 148}, {1080, 4, 5, 36}, {true, true}}},
	{34, {74250, {1920, 88, 44, 148}, {1080, 4, 5, 36}, {true, true}}}, {63, {297000, {1920, 88, 44, 148}, {1080, 4, 5, 36}, {true, true}}},
	{95, {297000, {3840, 176, 88, 296}, {2160, 8, 10, 72}, {true, true}}}, {97, {594000, {3840, 176, 88, 296}, {2160, 8, 10, 72}, {true, true}}},
};

uint32_t Size::hertz() const {
	auto points = static_cast<uint64_t>(across()) * down();
	return points ? static_cast<uint32_t>((khz * 100000ull + points / 2) / points) : 0;
}

bool Size::operator==(const Size &other) const {
	for (int i = 0; i < 4; i++)
		if (wide[i] != other.wide[i] || high[i] != other.high[i]) return false;
	return khz == other.khz && up[0] == other.up[0] && up[1] == other.up[1];
}

bool Size::sound() const {
	return khz >= 13000 && wide[0] >= 640 && high[0] >= 480 && wide[2] && high[1] && high[2] && across() <= 0x4000 && down() <= 0x4000 &&
		across() >= wide[0] + 80u && down() >= high[0] + 8u && hertz() >= 2300 && hertz() <= 50000;
}

void Screen::add(const Size &size, uint32_t most) {
	if (!size.sound() || size.khz > most || count == Most) return;
	for (size_t i = 0; i < count; i++)
		if (sizes[i] == size) return;
	sizes[count++] = size;
}

void Screen::detail(const uint8_t *at, uint32_t most) {
	Size size {};
	size.khz = (at[0] | at[1] << 8) * 10u;
	auto put = [](uint16_t (&to)[4], uint32_t visible, uint32_t dark, uint32_t before, uint32_t pulse) {
		if (before + pulse > dark) return false;
		to[0] = static_cast<uint16_t>(visible), to[1] = static_cast<uint16_t>(before), to[2] = static_cast<uint16_t>(pulse), to[3] = static_cast<uint16_t>(dark - before - pulse);
		return true;
	};
	bool good = put(size.wide, at[2] | (at[4] & 0xf0) << 4, at[3] | (at[4] & 0xf) << 8, at[8] | (at[11] & 0xc0) << 2, at[9] | (at[11] & 0x30) << 4) &&
		put(size.high, at[5] | (at[7] & 0xf0) << 4, at[6] | (at[7] & 0xf) << 8, at[10] >> 4 | (at[11] & 0xc) << 2, (at[10] & 0xf) | (at[11] & 3) << 4);
	if (!good || at[17] & 0x80) return;   // half pictures one after the other: not for us
	bool own = (at[17] & 0x18) == 0x18;    // pulses on wires of their own
	size.up[0] = own && at[17] & 2, size.up[1] = own && at[17] & 4;
	add(size, most);
}

bool Screen::read(const uint8_t *about, size_t length, uint32_t most) {
	count = 0;
	static constexpr uint8_t Head[] {0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0};
	auto whole = [](const uint8_t *block) {
		uint8_t sum = 0;
		for (size_t i = 0; i < Block; i++) sum = static_cast<uint8_t>(sum + block[i]);
		return !sum;
	};
	if (!about || length < Block || !whole(about)) return false;
	for (size_t i = 0; i < sizeof(Head); i++)
		if (about[i] != Head[i]) return false;
	width = about[21], height = about[22];
	if (!width || !height) width = height = 0;   // then it is a relation, not a size
	for (auto &letter : name) letter = 0;
	for (size_t at = 54; at < 126; at += 18) {
		if (about[at] || about[at + 1]) detail(about + at, most);
		else if (about[at + 3] == 0xfc)
			for (size_t i = 0; i < 13 && about[at + 5 + i] >= ' ' && about[at + 5 + i] < 127; i++) name[i] = static_cast<char>(about[at + 5 + i]);
	}
	for (int i = 12; i >= 0 && (!name[i] || name[i] == ' '); i--) name[i] = 0;
	// The second block: more sizes, also by number.
	if (about[126] && length >= 2 * Block && whole(about + Block) && about[Block] == 2) {
		auto more = about + Block;
		size_t details = more[2] <= 127 ? more[2] : 0;
		for (size_t at = 4; at < details && at + 1 + (more[at] & 0x1f) <= details; at += 1 + (more[at] & 0x1f))
			if (more[at] >> 5 == 2)
				for (size_t i = 1; i <= (more[at] & 0x1fu); i++)
					for (auto &one : Television)
						if (one.number == (more[at + i] <= 192 && more[at + i] > 128 ? more[at + i] & 0x7f : more[at + i])) add(one.size, most);
		for (size_t at = details; at >= 4 && at + 18 <= 127 && (more[at] || more[at + 1]); at += 18) detail(more + at, most);
	}
	for (size_t at = 38; at < 54; at += 2) {
		if (about[at] <= 1 || (about[at + 1] & 0x3f)) continue;   // empty, or not 60 pictures a second
		uint32_t wide = (about[at] + 31u) * 8, high = 0;
		switch (about[at + 1] >> 6) {
			case 0: high = wide * 10 / 16; break;
			case 1: high = wide * 3 / 4; break;
			case 2: high = wide * 4 / 5; break;
			default: high = wide * 9 / 16; break;
		}
		for (auto &size : Standard)
			if (size.wide[0] == wide && size.high[0] == high) add(size, most);
	}
	for (auto &one : Old)
		if (about[one.place] & one.bit) add(one.size, most);
	return count != 0;
}

}
