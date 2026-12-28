#include "picture.hpp"

namespace radeon {

// The registers of the picture part, as AMD numbers them on a card whose parts lie at their usual places. `reg` moves them to
// where this card has them. Most pieces are there several times; `step` is the way to the next one.
struct Picture::Block { uint32_t first, step; };
static constexpr uint32_t Usual[] {0x12, 0xc0, 0x34c0, 0x9000, 0x2403c00};
using Block = Picture::Block;

static constexpr Block One {0, 0};                 // for what is there only once
static constexpr Block Timing {0x4fea, 0x80}, Counter {0x39ee, 1}, Source {0x4f8a, 0x10};   // when each point is sent, and from which way out
static constexpr Block Reader {0x3aa5, 0xdc}, Colour {0x4185, 0x16b}, Mixer {0x9000, 0x15};   // reads the picture from memory; prepares it; mixes it
static constexpr Block Bright {0x90a8, 0x5e}, Late {0x9453, 0x90}, OutMix {0x93d8, 4}, OutColour {0x93f1, 0xd}, Out {0x4cff, 0x5a};   // on the way out
static constexpr Block Front {0x554b, 0x100};      // makes the signal of a line; its later half is the back, at the same distance
static constexpr Block Feeler {0x53d4, 8}, Side {0x5410, 0x1c}, Pins {0x5d90, 4}, Thin {0x5362, 2}, Rate {0x140, 4};
static constexpr Block Again {0x100, 1}, ReaderPower {0x3540, 2}, ColourPower {0x3549, 2}, Buffer {0x397b, 1}, Limits {0x39be, 9};

static constexpr uint32_t PairClock = 0x12f, ColourClock = 0x159, ColourClocks = 0x176, PowerDoor = 0x3555, MemoryStart = 0x3935, OwnClock = 0x39e5;
static constexpr uint32_t Rest = 0x39bc, SquareBuffer = 0x397a;
// The small processor.
static constexpr uint32_t HasProcessor = 0x358a, Control = 0x36b6, Control2 = 0x36c0, Word = 0x36b8, WordBack = 0x36aa, Alive = 0x36a3;
static constexpr uint32_t Windows = 0x3675, WindowStart = 0x3665, WindowEnd = 0x366d, OrdersRead = 0x3697, OrdersWritten = 0x3696;
// The thin line's engine.
static constexpr uint32_t ThinControl = 0x5358, ThinOwner = 0x5359, ThinState = 0x535b, ThinPart = 0x536e, ThinData = 0x5372;
// The power processor's own mailbox for pictures, and the clock that all lines are made from. These don't move.
static constexpr uint32_t Message = 0x1628a, Value = 0x16273, Reply = 0x16274, Mother = 0x16e37, Taken = 0x16e6a;

// Places in our part of the card's memory.
static constexpr uint32_t Orders = 0, OrdersSize = 0x2000, Trace = 0x4000, State = 0x18000, Bios = 0x40000, BiosMost = 0x100000;

static constexpr uint32_t Speeds[] {0x06, 0x0a, 0x14};   // of a DisplayPort line, in steps of 270 MHz

uint32_t Picture::reg(const Block &block, uint32_t which, uint32_t further) const {
	auto place = block.first + block.step * which + further;
	uint32_t base = 0;
	while (base + 1 < sizeof(Usual) / 4 && place >= Usual[base + 1]) base++;
	return display->base[base] + (place - Usual[base]);
}

struct Picture::Fixed { const Block *block; uint32_t further, value; };
void Picture::put(const Fixed *list, size_t count, uint32_t which) const {
	for (size_t i = 0; i < count; i++) put(reg(*list[i].block, which, list[i].further), list[i].value);
}
#define PUT(which, ...) do { static constexpr Fixed list[] {__VA_ARGS__}; put(list, sizeof(list) / sizeof(list[0]), which); } while (0)

// ---- What is there ----

Answer Picture::look() {
	step = "looking at the picture part";
	if (!chip.known()) return Answer::WrongChip;
	display = chip.find(Kind::Display), graphics = chip.find(Kind::Graphics);
	if (!display || display->bases < 4 || !graphics || !graphics->bases) return Answer::BadTable;
	auto found = findCard();
	if (found != Answer::Ok) return found;
	if (host.windowSize < Ours + OursSize) return Answer::NoWindow;
	// The card's own start tells the picture part where the memory begins. A driver only checks it.
	if ((get(reg(One, 0, MemoryStart)) & 0xffffff) != static_cast<uint32_t>(cardStart >> 24)) return Answer::NoMemory;
	uint32_t mother = get(Mother), taken = get(Taken) & 0x7f;
	base = taken ? static_cast<uint32_t>(((mother & 0x1ff) * 6553600000ull + (mother >> 16) * 100000ull) / 65536 * 4 / taken) : 0;
	if (base < 400000 || base > 1000000) base = 716666;
	findSockets();
	if (!sockets) return Answer::NoBoard;
	findPictures();
	return Answer::Ok;
}

// A pin from the BIOS's list: its register, and which bit of it.
uint32_t Picture::pin(uint32_t number, uint32_t &shift) const {
	auto table = biosTable(12);
	auto size = table ? half(table) : 0;
	for (uint32_t at = 4; at + 8 <= size && at < 1024; at += 8)
		if (byte(table + at + 6) == number) return shift = byte(table + at + 4), rom((table + at) & ~3u) >> ((table + at) & 2) * 8 | ((table + at) & 2 ? half(table + at + 2) << 16 : 0);
	return 0;
}

void Picture::findSockets() {
	sockets = 0;
	auto table = biosTable(22);
	if (!table || byte(table + 2) != 1 || byte(table + 3) < 4) return;
	auto count = byte(table + 6);
	for (uint32_t i = 0; i < count && i < 16 && sockets < Most; i++) {
		auto path = table + 8 + i * 16;
		auto object = half(path), notes = table + half(path + 2), encoder = half(path + 4);
		if (!half(path + 12)) continue;   // no device: not in use
		Socket one {};
		one.object = static_cast<uint8_t>(object);
		switch (one.object) {
			case 0x13: one.plug = Plug::Port; break;
			case 0x0c: case 0x03: case 0x04: one.plug = Plug::Hdmi; break;
			default: continue;             // USB-C and older ones
		}
		switch (encoder & 0xff) {
			case 0x1e: one.sender = 0; break;
			case 0x20: one.sender = 2; break;
			case 0x21: one.sender = 4; break;
			default: continue;
		}
		if ((encoder >> 8 & 0xf) == 2) one.sender++;
		bool line = false, feeler = false;
		for (uint32_t at = notes, n = 0; n < 16 && byte(at) != 0xff && byte(at + 1) >= 2; at += byte(at + 1), n++) {
			uint32_t shift = 0;
			if (byte(at) == 1) {
				auto place = pin(byte(at + 2), shift) - (Usual[2] + 0x28d1);
				one.line = static_cast<uint8_t>(place % 4 == 0 && place < 5 * 4 ? place / 4 : byte(at + 2) & 0xf), line = one.line < 5;
			} else if (byte(at) == 2 && pin(byte(at + 2), shift)) {
				static constexpr uint8_t Shifts[] {0, 8, 16, 24, 26, 28};
				for (uint8_t f = 0; f < 5; f++)
					if (Shifts[f] == shift) one.feeler = f, feeler = true;
			}
		}
		if (line && feeler && one.sender < Most) socket[sockets++] = one;
	}
}

bool Picture::plugged(uint32_t which) const { return which < sockets && get(reg(Feeler, socket[which].feeler)) >> 1 & 1; }

void Picture::findPictures() {
	auto small = [](uint32_t value) { return static_cast<uint16_t>(value & 0x7fff); };
	for (uint32_t i = 0; i < Most; i++) {
		auto &one = shown[i];
		one = {}, one.socket = -1, moved[i] = false, read[i] = 0;
		auto time = [&](uint32_t further) { return get(reg(Timing, i, further)); };
		if (!(time(0x17) >> 16 & 1)) continue;
		one.on = true;
		auto side = [&](uint16_t (&to)[4], uint32_t total, uint32_t dark, uint32_t pulse) {
			uint32_t start = small(dark), end = small(dark >> 16), length = small(pulse >> 16) - small(pulse);
			to[0] = static_cast<uint16_t>(start - end), to[1] = static_cast<uint16_t>(small(total) + 1 - start), to[2] = static_cast<uint16_t>(length), to[3] = static_cast<uint16_t>(end - length);
		};
		side(one.size.wide, time(0), time(1), time(2)), side(one.size.high, time(5), time(12), time(13));
		one.size.up[0] = !(time(3) & 1), one.size.up[1] = !(time(14) & 1);
		auto rate = get(reg(Rate, i)), parts = get(reg(Rate, i, 1)), whole = get(reg(Rate, i, 2));
		if (rate >> 4 & 1 && whole) one.size.khz = static_cast<uint32_t>(static_cast<uint64_t>(base) * parts / whole) * (1 + (get(reg(One, 0, PairClock)) >> (3 * i + 1) & 3));
		for (uint32_t s = 0; s < sockets; s++) {
			auto sender = socket[s].sender;
			if (!(get(reg(Front, sender, 0x27)) & 1)) continue;
			for (uint32_t front = 0; front < 5; front++)
				if (get(reg(Front, sender, 0x26)) >> (8 + front) & 1 && (get(reg(Front, front)) & 7) == i) one.socket = static_cast<int8_t>(s);
		}
		// Back from the way out to the memory. Only the simplest case can be taken over: one reader for the whole picture.
		auto source = get(reg(Source, i, 1)), out = source >> 16 & 0xf;
		if (source & 3 || out >= Most) continue;
		auto mixer = get(reg(OutMix, out)) & 0xf;
		if (mixer >= Most || (get(reg(Mixer, mixer, 1)) & 0xf) != 0xf) continue;
		auto reader = get(reg(Mixer, mixer)) & 0xf;
		if (reader >= Most || get(reg(ReaderPower, reader, 1)) >> 30) continue;
		read[i] = static_cast<uint8_t>(reader);
		auto from = [&](uint32_t further) { return get(reg(Reader, reader, further)); };
		one.row = (from(0x22) & 0x3fff) + 1;
		auto place = static_cast<uint64_t>(from(0x3c) & 0xffff) << 32 | from(0x3b);
		auto view = from(5);
		bool good = place >= cardStart && place - cardStart + static_cast<uint64_t>(one.row) * 4 * one.size.high[0] <= static_cast<uint64_t>(chip.memory) << 20;
		if (good) one.from = place - cardStart;
		one.plain = good && (from(0) & 0xfff) == 8 && !(from(2) & 0x1f) && !(from(0x35) & 0x303) && !(from(0xe) & 1) && !from(4) && !(from(0x24) & 0xf) &&
			(view & 0x3fff) == one.size.wide[0] && (view >> 16 & 0x3fff) == one.size.high[0] && one.row >= one.size.wide[0];
	}
}

// ---- Another place in memory ----

Answer Picture::turn(uint32_t screen, uint64_t from) {
	if (screen >= Most || !shown[screen].on || !shown[screen].plain) return Answer::NoScreen;
	auto &one = shown[screen];
	if (from & 0xfff || from + static_cast<uint64_t>(one.row) * 4 * one.size.high[0] > static_cast<uint64_t>(chip.memory) << 20) return Answer::BadSize;
	auto reader = read[screen];
	auto change = [&](uint64_t to) {
		to += cardStart;
		put(reg(Reader, reader, 0x26), high(to));
		put(reg(Reader, reader, 0x25), low(to));   // the lower half starts it
		return waitFor(reg(Reader, reader, 0x3b), 0xffffffff, low(to), 200);
	};
	arrive();
	auto answer = change(from);
	if (answer == Answer::NoCard) return answer;
	if (answer == Answer::Ok && (get(reg(Reader, reader, 0x3c)) & 0xffff) != high(from + cardStart)) answer = Answer::WrongResult;
	if (answer != Answer::Ok) return change(one.from), answer;
	if (!ours && !moved[screen]) moved[screen] = true, first[screen] = one.from;
	one.from = from;
	return Answer::Ok;
}

// ---- The small processor, and the power processor ----

Answer Picture::wakeProcessor() {
	auto the = [&](uint32_t place) { return reg(One, 0, place); };
	if (!(get(the(HasProcessor)) >> 16 & 1)) return Answer::NoBoard;
	auto size = (rom(0) >> 16 & 0xff) * 512;
	if (half(0) != 0xaa55 || !size || size > BiosMost) return Answer::NoBoard;
	// The one from the PC's start may still run: it is asked to stop first.
	if (get(the(Control)) >> 16 & 1 && !(get(the(Control2)) & 1)) {
		put(the(Word), 0x10020000);
		if (waitFor(the(WordBack), 0xffffffff, 0xdeaddead, 100) == Answer::NoCard) return Answer::NoCard;
		waitFor(the(Control), 1 << 20, 1 << 20, 100);
	}
	change(the(Control2), 0, 1);
	change(the(Control), 1 << 16, 0);
	fill(Orders, Bios);
	for (uint32_t i = 0; i < size; i += 4) word(Bios + i, rom(i));
	arrive();
	for (uint32_t i = 2; i < 8; i++) put(the(WindowEnd) + i, 0);
	static constexpr uint32_t Zero[] {OrdersRead, OrdersWritten, 0x369f, 0x369e, 0x369b, 0x369a, Alive, Word, WordBack};
	for (auto one : Zero) put(the(one), 0);
	// What it sees of the card's memory: the BIOS, the orders, its notes for others, its own state.
	struct { uint32_t place, size; } parts[] {{Bios, size}, {Orders, 0x4000}, {Trace, 0x10040}, {State, 0xb8c0}};
	for (uint32_t i = 0; i < 4; i++) {
		auto from = address(parts[i].place);
		put(the(Windows) + 2 * (3 + i), low(from)), put(the(Windows) + 2 * (3 + i) + 1, high(from));
		put(the(WindowStart) + 3 + i, 0x63000000 + (i << 24));
		put(the(WindowEnd) + 3 + i, 0x83000000 + (i << 24) + parts[i].size);
	}
	put(the(0x3658), low(address(Trace))), put(the(0x3659), high(address(Trace))), put(the(0x3662), 0x8001003f);
	put(the(0x3698), 0xa0000010), put(the(0x3699), 0x10030);
	put(the(0x3694), 0x64000000), put(the(0x3695), OrdersSize);
	put(the(0x369c), 0x64002000), put(the(0x369d), OrdersSize);
	put(the(0x36b1), 0);
	change(the(0x3802), 1, 0);
	put(the(0x36b2), 0);
	put(the(Control), 0x90000);
	change(the(Control2), 1, 0);
	mailed = 0;
	return waitFor(the(Alive), 3, 3, 500);
}

Answer Picture::mail(uint32_t kind, uint32_t part, const uint32_t *words, uint32_t count) {
	word(Orders + mailed, kind | part << 8 | count * 4 << 24);
	for (uint32_t i = 0; i < 15; i++) word(Orders + mailed + 4 + i * 4, i < count ? words[i] : 0);
	arrive();
	mailed = (mailed + 64) % OrdersSize;
	put(reg(One, 0, OrdersWritten), mailed);
	return waitFor(reg(One, 0, OrdersRead), 0xffffffff, mailed, 300);
}

// The end of a line on the card: 0 off, 1 on, 11 how strong it sends. `mode`: 0 DisplayPort, 2 DVI, or the strength.
Answer Picture::sender(uint32_t which, uint32_t action, uint32_t mode, uint32_t lanes, uint32_t clock) {
	auto &one = socket[which];
	uint32_t words[15] {one.sender | action << 8 | mode << 16 | lanes << 24, clock, (one.feeler + 1u) | static_cast<uint32_t>(action == 1 ? 0 : one.object) << 16 | 0xf6000000};
	return mail(128, 1, words, 15);
}

Answer Picture::clock(uint32_t message, uint32_t value, uint32_t *back) const {
	put(Reply, 0);
	put(Value, value);
	put(Message, message);
	for (uint32_t i = 0; i < 300; i++) {
		auto answer = get(Reply);
		if (answer == 0xffffffff && get(MemorySize) == 0xffffffff) return Answer::NoCard;
		if (answer) {
			if (back) *back = get(Value);
			return answer == 1 ? Answer::Ok : Answer::Refused;
		}
		pause(i < 100 ? 20 : 1000);
	}
	return Answer::TooLate;
}

// The clocks, for all pictures together. The memory's stays at its highest while a picture stands: to change it, the picture part
// would have to know exactly how long the pictures can wait. That is a thing for later; it costs some power.
Answer Picture::clocks() {
	uint32_t count = 0;
	uint64_t points = 0;
	for (auto &one : shown)
		if (one.on) count++, points += one.size.khz;
	auto fast = [&](uint32_t which, uint32_t most, uint32_t &to) {
		uint32_t steps = 0;
		auto answer = clock(0xb, which << 16 | 0xff, &steps);
		if (answer == Answer::Ok) answer = (steps & 0xff) ? clock(0xb, which << 16 | ((steps & 0xff) - 1), &to) : Answer::Refused;
		to &= 0xffff;
		if (to > most) to = most;
		return answer == Answer::Ok && !to ? Answer::Refused : answer;
	};
	struct { uint32_t which, most, rest; } all[] {{2, 0xffff, 0}, {0xb, 1000, 0}, {0xc, 0xffff, 0}, {8, 1200, 1}, {9, 1200, 1}};
	Answer answer;
	if ((answer = clock(0x11, count ? 0 : 1)) == Answer::NoCard || answer == Answer::TooLate) return answer;
	for (auto &one : all) {
		uint32_t to = 0;
		if ((answer = fast(one.which, one.most, to)) != Answer::Ok) return answer;
		if ((answer = clock(9, one.which << 16 | (count || one.rest ? to : 0))) != Answer::Ok) return answer;
	}
	if ((answer = clock(0xd, count ? 80 : 0)) != Answer::Ok) return answer;   // how slow it may get between two requests, in MHz
	if ((answer = clock(0xe, count)) != Answer::Ok) return answer;
	for (uint32_t i = 0; i < Most; i++) put(reg(One, 0, ColourClock + i), 0x00ff00ff);
	put(reg(One, 0, ColourClocks), 0x1111);
	// How long before its end the buffer has to be filled again, and so on; four times the same, because we never switch.
	auto part = points * 381 / 533250;
	uint32_t limits[] {0x3ae, 0x3ae, 0x28a, 0x600, 0x524, 0xffff, 0x50c, static_cast<uint32_t>(part > 1000 ? 1000 : part), 0};
	for (uint32_t set = 0; set < 4; set++)
		for (uint32_t i = 0; i < 9; i++) put(reg(Limits, set, i), limits[i]);
	put(reg(One, 0, 0x39bd), 0);
	return Answer::Ok;
}

// ---- Taking the picture part ----

Answer Picture::begin() {
	if (!display) return Answer::NoCard;
	ours = true;
	for (uint32_t i = 0; i < Most; i++) moved[i] = false;
	step = "the picture part's own processor";
	auto answer = wakeProcessor();
	if (answer != Answer::Ok) return answer;
	step = "clearing the screens";
	allDark();
	step = "preparing the picture part";
	uint32_t groups[] {0x0700}, group;
	if ((answer = mail(128, 3, groups, 1)) != Answer::Ok) return answer;
	for (group = 0; group < 4; group++)
		if ((answer = mail(128, 3, &group, 1)) != Answer::Ok) return answer;
	prepare();
	step = "the clocks of the picture part";
	return clocks();
}

void Picture::allDark() {
	auto the = [&](uint32_t place) { return reg(One, 0, place); };
	change(the(PowerDoor), 0, 1);
	for (uint32_t i = 0; i < Most; i++) change(reg(ReaderPower, i), 0x100, 0), change(reg(ColourPower, i), 0x100, 0);
	for (uint32_t i = 0; i < Most; i++) waitFor(reg(ReaderPower, i, 1), 0xc0000000, 0, 10), waitFor(reg(ColourPower, i, 1), 0xc0000000, 0, 10);
	change(the(PowerDoor), 1, 0);
	for (uint32_t i = 0; i < sockets; i++)
		if (get(reg(Front, socket[i].sender, 0x27)) & 1) silent(i);
	for (uint32_t i = 0; i < Most; i++) still(i, i), shown[i] = {}, shown[i].socket = -1, read[i] = static_cast<uint8_t>(i);
}

// A line sends nothing any more.
void Picture::silent(uint32_t which) {
	auto sender = socket[which].sender;
	auto back = get(reg(Front, sender, 0x26));
	bool port = !(back >> 16 & 7);
	for (uint32_t front = 0; front < 5 && port; front++)
		if (back >> (8 + front) & 1 && get(reg(Front, front, 0x81)) & 1) {
			put(reg(Front, front, 0x81), 0x201);
			put(reg(Front, front, 0x81), 0x200);   // after the picture that is being sent
			waitFor(reg(Front, front, 0x81), 1 << 16, 0, 60);
			put(reg(Front, front, 0x82), 1);
		}
	if (port) note(which, 0x600, 2);          // the screen may sleep
	this->sender(which, 0, port ? 0 : 2, 0, 0);
	if (port) put(reg(Front, sender, 0x8d), 0), put(reg(Front, sender, 0x7d), 0);
	else {
		uint32_t words[] {0, (0x14u + sender) | 0x010f0000, 0xff, 0};
		mail(128, 2, words, 4);
	}
	put(reg(Front, sender, 0x26), 0);
}

// A timing stops, and with it a reader and what lies between them.
void Picture::still(uint32_t screen, uint32_t reader) {
	if (get(reg(Timing, screen, 0x17)) >> 16 & 1) {
		change(reg(Reader, reader, 0xe), 0, 1);
		put(reg(Timing, screen, 0x17), 0x1200);
		waitFor(reg(Timing, screen, 0x17), 1 << 16, 0, 100);
	}
	put(reg(Source, screen, 1), 0xffff0000);
	put(reg(Counter, screen), 0);
	put(reg(Timing, screen, 0x5b), 0);
	put(reg(Source, screen, 5), 0);
	change(reg(Rate, screen), 0x10, 0);
	put(reg(Reader, reader, 0xe), 0xb);
	put(reg(Reader, reader, 0x11), 0);
	put(reg(Reader, reader, 0x37), 0);
	PUT(reader, {&Mixer, 0, 0xf}, {&Mixer, 1, 0xf}, {&Mixer, 2, 0xf}, {&Mixer, 5, 0xf});
	put(reg(OutMix, screen), 0x10f);
	put(reg(Out, screen, 0x4d), 0);
}

void Picture::prepare() {
	auto the = [&](uint32_t place) { return reg(One, 0, place); };
	static constexpr uint32_t Old[] {0xcc, 0xce, 0xf8, 0xf9, 0xfa, 0xfb};   // the pictures of old PCs
	for (auto one : Old) put(the(one), 0);
	put(the(0x52ef), 7), put(the(0x539e), 0), put(the(0x39f4), 0);
	for (uint32_t i = 0; i < Most; i++) {
		put(reg(Buffer, i), 4);               // the same share for each
		put(reg(Timing, i, 0x31), 0x02000000);
		put(reg(Source, i), 0x1000);
		put(reg(Front, i, 0x54), 1);
	}
	put(the(0x3984), 0x00400100), put(the(0x3985), 0x047f0000), put(the(SquareBuffer), 2);
	put(the(Rest), 0x22);                    // the memory neither rests nor changes its clock
	for (uint32_t i = 0; i < sockets; i++) openLine(i);
}

// The pins of a socket lead to the engine that can talk over them.
void Picture::openLine(uint32_t which) const {
	auto line = socket[which].line;
	bool port = socket[which].plug == Plug::Port;
	put(reg(Pins, line, 2), 0);
	put(reg(Pins, line), port ? 0x11010 : 0x1010);
	put(reg(Pins, line, 1), 0);
	change(reg(One, 0, 0x5ddd), 1u << (12 + line), port ? 0 : 1u << (12 + line));
	change(reg(One, 0, 0x5dbf), 3u << (10 + 2 * line), 1u << (10 + 2 * line));
	if (!port) return;
	put(reg(Side, line, 9), 0x21c7a), put(reg(Side, line, 10), 0x103d1010);
	put(reg(Side, line), line << 20 | 0x11);
	waitFor(reg(Side, line), 1 << 5, 1 << 5, 5);
	put(reg(Side, line), line << 20 | 1);
	waitFor(reg(Side, line), 1 << 5, 0, 5);
}

// ---- Talking with a screen ----

// The side line of DisplayPort. `what`: 8 writes a note, 9 reads one, 4 and 5 (more follows) or 0 and 1 are for the thin line through it.
bool Picture::side(uint32_t which, uint32_t what, uint32_t place, uint8_t *bytes, uint32_t count) const {
	for (uint32_t i = 0; i < 12; i++) {
		bool again = false;
		if (sideOnce(which, what, place, bytes, count, again)) return true;
		if (!again) return false;
		pause(500);
	}
	return false;
}

bool Picture::sideOnce(uint32_t which, uint32_t what, uint32_t place, uint8_t *bytes, uint32_t count, bool &again) const {
	auto line = socket[which].line;
	auto the = [&](uint32_t further) { return reg(Side, line, further); };
	bool reads = what & 1;
	change(the(2), 0, 1 << 16);
	if (waitFor(the(2), 0xc, 4, 5) != Answer::Ok) return false;
	put(the(3), 2);
	put(the(1), (4 + (reads ? 0 : count)) << 16);
	uint32_t head[] {what << 4 | (place >> 16 & 0xf), place >> 8 & 0xff, place & 0xff, count - 1};
	for (uint32_t i = 0; i < 4 + (reads ? 0 : count); i++) put(the(6), (i ? 0 : 1u << 31) | (i < 4 ? head[i] : bytes[i - 4]) << 8);
	change(the(1), 0, 1);
	bool good = false;
	if (waitFor(the(4), 1, 1, 5) == Answer::Ok) {
		auto state = get(the(4));
		auto came = state >> 24 & 0x1f;
		again = true;
		if (!(state & 0xfffe80) && came) {
			put(the(6), 0x80000001);
			auto reply = get(the(6)) >> 8 & 0xff;
			if (!reply && came == (reads ? count + 1 : 1)) {
				good = true;
				for (uint32_t i = 0; i < count && reads; i++) bytes[i] = static_cast<uint8_t>(get(the(6)) >> 8);
			} else again = reply & 0xa0 || !reply;   // "later"; anything else is a no
		}
	}
	change(the(2), 1 << 16, 1 << 17);
	return good;
}

// The thin line of HDMI.
bool Picture::thin(uint32_t which, uint32_t from, uint8_t *to, uint32_t count) const {
	auto line = socket[which].line;
	auto the = [&](uint32_t place) { return reg(One, 0, place); };
	change(the(ThinOwner), 0, 1 << 20);
	if (waitFor(the(ThinOwner), 0xc, 4, 20) != Answer::Ok) return false;
	put(reg(Thin, line), 0x01f40202), put(reg(Thin, line, 1), 0x03000040);
	put(the(ThinControl), 8 | line << 8);
	put(the(ThinPart), 1 << 16 | 0x1100);
	put(the(ThinData), 0x8000a000), put(the(ThinData), from << 8);
	put(the(ThinPart) + 1, count << 16 | 0x3101);
	put(the(ThinData), 0xa100);
	put(the(ThinControl), 0x00100000 | line << 8);
	put(the(ThinControl), 0x00100001 | line << 8);
	bool good = waitFor(the(ThinState), 4, 4, 100) == Answer::Ok && !(get(the(ThinState)) & 0xf1f0);
	if (good) {
		put(the(ThinData), 0x80030001);
		for (uint32_t i = 0; i < count; i++) to[i] = static_cast<uint8_t>(get(the(ThinData)) >> 8);
	}
	put(the(ThinControl), 0x00100008 | line << 8);
	put(the(ThinOwner), 0x00300004);
	return good;
}

size_t Picture::ask(uint32_t which, uint8_t *to) {
	if (which >= sockets) return 0;
	if (!ours) openLine(which);
	for (uint32_t block = 0; block < Screen::Blocks; block++) {
		auto at = to + block * Screen::Block;
		auto from = static_cast<uint32_t>(block * Screen::Block);
		bool good = true;
		if (socket[which].plug == Plug::Port) {
			auto place = static_cast<uint8_t>(from);
			good = side(which, 4, 0x50, &place, 1);
			for (uint32_t i = 0; i < Screen::Block && good; i += 16) good = side(which, i + 16 < Screen::Block ? 5 : 1, 0x50, at + i, 16);
		} else good = thin(which, from, at, Screen::Block);
		if (!good) return from;
		if (!to[126]) return Screen::Block;
	}
	return Screen::Blocks * Screen::Block;
}

// ---- A picture ----

Answer Picture::show(uint32_t screen, uint32_t which, const Size &size, uint64_t from, uint32_t row) {
	step = "checking the picture";
	if (!ours) return Answer::NoCard;
	if (screen >= Most || which >= sockets || !plugged(which)) return Answer::NoScreen;
	if (!size.sound() || size.khz > fastest(which) || row < size.wide[0] || row % 64 || row > 0x4000 || from & 0xfff ||
		from + static_cast<uint64_t>(row) * 4 * size.high[0] > static_cast<uint64_t>(chip.memory) << 20) return Answer::BadSize;
	for (uint32_t i = 0; i < Most; i++)
		if (i == screen || shown[i].socket == static_cast<int8_t>(which)) dark(i);
	auto &one = shown[screen];
	one = {true, static_cast<int8_t>(which), size, from, row, true};
	auto answer = clocks();
	if (answer == Answer::Ok) {
		step = "the timing of the picture";
		answer = timing(screen, which, size);
	}
	if (answer == Answer::Ok) {
		step = "the line to the screen";
		answer = line(screen, which, size);
	}
	if (answer == Answer::Ok) {
		step = "reading the picture";
		arrive();
		reader(screen, size, from, row);
		answer = waitFor(reg(Reader, screen, 0x3b), 0xffffffff, low(from + cardStart), 200);
	}
	if (answer != Answer::Ok && answer != Answer::NoCard) dark(screen);
	return answer;
}

void Picture::dark(uint32_t screen) {
	if (!ours || screen >= Most || !shown[screen].on) return;
	change(reg(Reader, screen, 0xe), 0, 1);
	if (shown[screen].socket >= 0) silent(static_cast<uint32_t>(shown[screen].socket));
	still(screen, screen);
	shown[screen] = {}, shown[screen].socket = -1;
	clocks();
}

void Picture::end() {
	step = "the end";
	if (!display) return;
	if (!ours) {
		for (uint32_t i = 0; i < Most; i++)
			if (moved[i]) turn(i, first[i]), moved[i] = false;
		return;
	}
	for (uint32_t i = 0; i < Most; i++) dark(i);
	put(reg(One, 0, Rest), 0);
	put(reg(One, 0, Word), 0x10020000);
	waitFor(reg(One, 0, WordBack), 0xffffffff, 0xdeaddead, 100);
	change(reg(One, 0, Control2), 0, 1);
	change(reg(One, 0, Control), 1 << 16, 0);
	for (uint32_t i = 3; i < 7; i++) put(reg(One, 0, WindowEnd) + i, 0);
	put(reg(One, 0, 0x3662), 0);
	ours = false;
}

// Microseconds in points of this size.
static uint32_t points(const Size &size, uint32_t tenths) { return static_cast<uint32_t>((static_cast<uint64_t>(size.khz) * tenths + 5000) / 10000); }

Answer Picture::timing(uint32_t screen, uint32_t which, const Size &size) {
	auto time = [&](uint32_t further, uint32_t value) { put(reg(Timing, screen, further), value); };
	bool port = socket[which].plug == Plug::Port;
	uint32_t across = size.across(), down = size.down();
	uint32_t left = size.wide[2] + size.wide[3], top = size.high[2] + size.high[3];
	PUT(screen, {&Out, 2, 0xc900}, {&Out, 1, 0}, {&Out, 6, 1});
	put(reg(Out, screen), port ? 0x11 : 0);
	change(reg(One, 0, PairClock), 7u << (3 * screen), (port ? 2u : 6u) << (3 * screen));
	put(reg(Source, screen, 5), 3), time(0x5b, 3);
	if (port) {
		// DisplayPort: the points come from the mother of all lines, as a fraction, two at a time.
		put(reg(Rate, screen, 1), size.khz * 500);
		put(reg(Rate, screen, 2), base * 1000);
		change(reg(Rate, screen), 0, 0x1010);
	} else {
		// HDMI: a clock of its own. The small processor sets it, and leads it to the timing.
		auto sender = socket[which].sender;
		change(reg(Rate, screen), 0x1010, 0);
		uint32_t words[] {size.khz * 10, (0x14u + sender) | 0x1e00 | 0x20000, screen, 0};
		auto answer = mail(128, 2, words, 4);
		if (answer != Answer::Ok) return answer;
		put(reg(Again, sender), 0);
	}
	time(0, across - 1), time(2, static_cast<uint32_t>(size.wide[2]) << 16), time(1, left << 16 | (across - size.wide[1])), time(3, !size.up[0]);
	time(5, down - 1), time(7, down - 1), time(6, down - 1), time(13, static_cast<uint32_t>(size.high[2]) << 16), time(12, top << 16 | (down - size.high[1])), time(14, !size.up[1]);
	put(reg(Counter, screen), 0);
	time(0x17, 0x1000);
	// The next picture's settings are taken as early as possible in the dark time, so that reading can begin early.
	uint32_t start = down - size.high[0] - 1, late = start > top + 1 ? start - top - 1 : 0;
	time(0x5c, start), time(0x5d, points(size, 12) << 16 | (across + 3) / 4), time(0x5e, points(size, 15));
	auto counter = (down - size.high[1]) << 16 | late;
	put(reg(Counter, screen), counter);
	put(reg(Source, screen, 2), 0), time(4, 0);
	PUT(screen, {&Out, 0x4d, 1}, {&Out, 0xa, 0}, {&Out, 0x1b, 0}, {&Out, 0x1a, 0}, {&Out, 0x19, 0}, {&Out, 0x18, 0}, {&Out, 0x45, 0}, {&Out, 0x46, 0});
	put(reg(Out, screen, 0x17), static_cast<uint32_t>(size.wide[0]) << 16 | size.high[0]);
	put(reg(Out, screen, 0x15), 0x41);        // black, until the picture comes
	put(reg(Source, screen, 6), 0);
	put(reg(Source, screen, 1), 0xfff00000 | screen << 16);
	put(reg(Counter, screen), counter | 1u << 31);
	time(0x17, 0x1201);
	time(9, 0x20003), time(0x57, 0x20000), time(0x2a, 0), time(0x58, 0);
	return waitFor(reg(Timing, screen, 0x17), 1 << 16, 1 << 16, 100);
}

// The points go from the timing into the line through a small buffer, which has to begin empty.
Answer Picture::fresh(uint32_t front, bool port) const {
	auto the = reg(Front, front, 6);
	uint32_t rest = port ? 0x100 : 0;
	put(the, rest | 0x1c);
	put(the, rest | 0x1e);
	auto answer = waitFor(the, 1 << 20, 1 << 20, 10);
	put(the, rest | 0x1c);
	auto after = waitFor(the, 1 << 20, 0, 10);
	put(the, rest | 0x1d);
	return answer == Answer::Ok ? after : answer;
}

Answer Picture::line(uint32_t screen, uint32_t which, const Size &size) {
	auto front = socket[which].sender;          // the front of the same number belongs to it
	auto the = [&](uint32_t further, uint32_t value) { put(reg(Front, front, further), value); };
	uint32_t across = size.across(), down = size.down();
	the(0, screen | screen << 4 | 0x100);
	if (socket[which].plug == Plug::Hdmi) {
		uint32_t words[] {front | 0x04020f00u, size.khz / 10, 0};
		auto answer = mail(128, 0, words, 3);
		if (answer != Answer::Ok) return answer;
		the(0x26, 0x20000 | 0x100u << front);
		if ((answer = sender(which, 1, 2, 4, size.khz / 10)) != Answer::Ok) return answer;
		return fresh(front, false);
	}
	// What the screen is told about the picture's measures.
	the(0x7e, 0x01000000), the(0x7f, 0x20000000), the(0x83, 0);
	the(0xc1, across << 16 | down);
	the(0xc2, static_cast<uint32_t>(size.wide[2] + size.wide[3]) << 16 | (size.high[2] + size.high[3]));
	the(0xc3, (size.wide[2] | (size.up[0] ? 0u : 0x8000u)) << 16 | size.high[2] | (size.up[1] ? 0 : 0x8000));
	the(0xc4, static_cast<uint32_t>(size.wide[0]) << 16 | size.high[0]);
	the(0xa5, 0), the(0xa0, 0);
	the(0x26, 0x100u << front);
	uint8_t can[15] {};
	if (!side(which, 9, 0, can, 15) || !can[1]) return Answer::NoScreen;
	uint32_t most = can[2] & 0x1f;
	if (most != 1 && most != 2) most = 4;
	// The slowest line that carries the picture, and then the faster ones. Each gets two chances.
	Answer answer = Answer::BadSize;
	for (int i = 0; i < 6; i++) {
		auto speed = Speeds[i / 2];
		if (speed > can[1] || size.khz * 3ull > speed * 27000ull * most) continue;
		answer = lesson(which, most, speed, can);
		if (answer == Answer::NoCard) return answer;
		if (answer != Answer::Ok) continue;
		auto clock = speed * 27000;
		answer = fresh(front, true);
		the(0x7e, 0x41000000);                  // two points at a time
		the(0x85, 0), the(0x86, 0x8000), the(0x87, static_cast<uint32_t>(size.khz * 0x8000ull / clock)), the(0x85, 0x500);
		the(0x81, 0), the(0x82, 1);
		pause(10);
		the(0x82, 0);
		if (answer == Answer::Ok) answer = fresh(front, true);
		pause(100);
		the(0x81, 1);
		return answer;
	}
	return answer;
}

// A DisplayPort screen has to learn to follow the line: first its clock, then where each word begins. It says what it wishes.
Answer Picture::lesson(uint32_t which, uint32_t lanes, uint32_t speed, const uint8_t *can) {
	auto front = socket[which].sender;
	auto the = [&](uint32_t further, uint32_t value) { put(reg(Front, front, further), value); };
	auto clock = speed * 2700;
	auto answer = sender(which, 0, 0, 0, 0);
	if (answer != Answer::Ok) return answer;
	the(0x80, lanes - 1), the(0x93, 0x1ff10);
	if ((answer = sender(which, 1, 0, lanes, clock)) != Answer::Ok) return answer;
	bool awake = false;
	for (int i = 0; i < 5 && !awake; i++)
		if (!(awake = note(which, 0x600, 1))) pause(1000);
	if (!awake || !note(which, 0x107, 0x10) || !note(which, 0x101, static_cast<uint8_t>(lanes | (can[2] & 0x80))) || !note(which, 0x100, static_cast<uint8_t>(speed))) return Answer::NoScreen;
	uint32_t last = can[2] & 0x40 ? 3 : 2, rest = can[14] & 0x7f;
	uint8_t strength = 0;
	uint32_t numbers[] {1, last};
	for (auto number : numbers) {
		auto force = [&] {
			for (uint32_t i = 0; i < lanes; i++)
				if (sender(which, 11, strength & 0x1b, lanes, clock) != Answer::Ok) return false;
			return true;
		};
		if (number == 1) the(0x8d, 0), the(0x7d, 0), the(0x8c, 0), the(0x92, 0);
		if (!force()) return Answer::TooLate;
		if (number != 1) the(0x8d, number - 1), the(0x7d, 0), the(0x8c, 0), the(0x92, 0);
		uint8_t first[] {static_cast<uint8_t>(0x20 | number), strength, strength, strength, strength};
		if (!side(which, 8, 0x102, first, 1 + lanes)) return Answer::NoScreen;
		bool learnt = false;
		uint32_t same = 0;
		for (uint32_t i = 0; i < 10 && !learnt; i++) {
			pause(number == 1 ? 100 : rest ? (rest > 4 ? 4 : rest) * 4000 : 400);
			uint8_t state[6] {};
			if (!side(which, 9, 0x202, state, 6)) return Answer::NoScreen;
			uint8_t want = number == 1 ? 1 : 7, swing = 0, clear = 0;
			learnt = number == 1 || state[2] & 1;
			for (uint32_t lane = 0; lane < lanes; lane++) {
				auto now = state[lane / 2] >> lane % 2 * 4, wish = state[4 + lane / 2] >> lane % 2 * 4;
				if ((now & want) != want) learnt = false;
				if (number != 1 && !(now & 1)) return Answer::Refused;   // it has lost the clock: from the beginning
				if ((wish & 3) > swing) swing = wish & 3;
				if ((wish >> 2 & 3) > clear) clear = wish >> 2 & 3;
			}
			if (learnt) break;
			if (clear > 3 - swing) clear = static_cast<uint8_t>(3 - swing);   // more than this no line can do
			auto next = static_cast<uint8_t>(swing | (swing == 3 ? 4 : 0) | clear << 3 | (clear == 3 ? 0x20 : 0));
			same = next == strength ? same + 1 : 0;
			if (same == 5) break;
			strength = next;
			if (!force()) return Answer::TooLate;
			uint8_t all[] {strength, strength, strength, strength};
			if (!side(which, 8, 0x103, all, lanes)) return Answer::NoScreen;
		}
		if (!learnt) return note(which, 0x102, 0), Answer::Refused;
	}
	the(0x84, 0), the(0x88, 0x10002000), the(0x93, 0x1ff10), the(0x7d, 0x10), the(0x8c, 0), the(0x92, 0);
	return note(which, 0x102, 0) ? Answer::Ok : Answer::NoScreen;
}

void Picture::reader(uint32_t screen, const Size &size, uint64_t from, uint32_t row) const {
	auto the = [&](uint32_t further, uint32_t value) { put(reg(Reader, screen, further), value); };
	uint32_t across = size.across(), down = size.down(), wide = size.wide[0], high = size.high[0];
	uint32_t area = high << 16 | wide;
	put(reg(Timing, screen, 0x67), 0);
	put(reg(Timing, screen, 0x60), 1);          // from here on all changes wait, and come together
	put(reg(Out, screen, 0x15), 0);
	put(reg(Out, screen, 0x4d), 3);
	the(0xf, 1), the(0x14, 0x04000000);
	auto follow = screen << 4;
	the(0xe, follow | 0xb);
	the(0x3a, 0), put(reg(Colour, screen), 0x10), the(0x13, 0x100), the(0x87, 0x00e00000);
	the(0x43, 0x56), the(0xc, 0x033d1b40), the(0xd, 0x003d1b01);

	// When each piece has to be asked for, counted by the picture part's own clock. The sums are those of AMD's display_rq_dlg_calc_32.c
	// for the simplest case: no scaling, no layers, points in lines.
	uint32_t own = get(reg(One, 0, OwnClock));
	uint64_t mhz = own >> 12 & 1 && (own & 0xf) == 2 ? 50 : 100;
	auto cycles = [&](uint64_t count) { return static_cast<uint32_t>(count * mhz * 1000 / size.khz); };   // the time of that many points
	uint32_t left = size.wide[2] + size.wide[3], top = size.high[2] + size.high[3];
	// How many lines before the picture reading begins, in quarters: at least 60 microseconds.
	auto ahead = static_cast<uint32_t>((60ull * 4 * size.khz / 1000 + across - 1) / across) + 2;
	uint32_t room = (down - high - 2) * 4;
	if (ahead < 13) ahead = 13;
	if (ahead > room) ahead = room;
	if (ahead > 255) ahead = 255;
	the(0x5e, top << 16 | cycles(left)), the(0x5f, (down - size.high[1] + 1) * 4), the(0x60, cycles(across * 256ull)), the(0x61, cycles(220));
	the(0x77, cycles(1 << 19)), the(0x75, cycles(wide)), the(0x74, cycles(wide));
	the(0x62, ahead << 24 | 1 << 19), the(0x63, 1 << 19), the(0x64, 0x201), the(0x70, 0x80);
	static constexpr uint8_t Nothing[] {0x65, 0x66, 0x67, 0x68, 0x69, 0x6a, 0x6b, 0x6c, 0x6d, 0x6e, 0x6f, 0x71, 0x72, 0x73, 0x49, 0x4b, 0x4d, 0x4e};
	for (auto one : Nothing) the(one, 0);
	auto request = cycles(64 * 1024);           // a request brings 64 points
	the(0x44, cycles(4ull * across) << 16), the(0x45, 0xe0000000 | static_cast<uint32_t>(20 * mhz));
	the(0x46, 0x08000000 | request), the(0x47, request), the(0x48, 0x08000000), the(0x4a, 0x08000000);
	the(0x93, 4);                               // no pointer of its own: macOS draws it

	PUT(screen, {&Colour, 0xb, 0x24000101}, {&Colour, 0xa, 8}, {&Colour, 0x19, 0}, {&Colour, 0x29, 0}, {&Colour, 0x5c, 0}, {&Colour, 0x28, 0},
		{&Colour, 0x5b, 0}, {&Colour, 0x78, 0}, {&Colour, 0x69, 0}, {&Colour, 0xc2, 0x1f000},
		{&Colour, 0x47, 0}, {&Colour, 0x38, 0}, {&Colour, 0x4c, 0}, {&Colour, 0x36, 0}, {&Colour, 0x4f, 0}, {&Colour, 0x50, 0x1f00});
	put(reg(Colour, screen, 0x4d), area), put(reg(Colour, screen, 0x4e), area);
	PUT(screen, {&Mixer, 1, 0xf}, {&Mixer, 3, 0xffff0422}, {&Mixer, 6, 0x1f000}, {&Mixer, 7, 0x1f000}, {&Mixer, 8, 0x1f000},
		{&Mixer, 9, 0}, {&Mixer, 0xa, 0}, {&Mixer, 0xb, 0}, {&Mixer, 0xc, 0}, {&Mixer, 0xd, 4},
		{&Late, 0, 0}, {&Late, 0x40, 0}, {&Late, 0x37, 0x10}, {&Bright, 0, 0}, {&Bright, 0x4b, 0},
		{&OutColour, 0, 1}, {&OutColour, 1, 0x2000}, {&OutColour, 2, 0}, {&OutColour, 3, 0x20000000}, {&OutColour, 4, 0}, {&OutColour, 5, 0}, {&OutColour, 6, 0x2000});
	put(reg(One, 0, 0x93f0), 0);
	put(reg(Mixer, screen), screen), put(reg(Mixer, screen, 2), screen), put(reg(Mixer, screen, 5), screen);
	put(reg(OutMix, screen), 0x100 | screen);
	for (uint32_t i = 4; i < 12; i += 2) the(i, 0), the(i + 1, area);
	auto shape = get(at(graphics, {0x13de, 0}));    // how the memory is divided, in another order of the same values
	auto blocks = (shape & 7) | (shape >> 3 & 7) << 6 | (shape >> 6 & 3) << 12 | (shape >> 8 & 7) << 16;
	the(0x35, 0), the(1, blocks), the(2, 0), the(0x22, row - 1), the(0, 8);
	the(0x36, 0), the(0x24, 0);
	auto place = from + cardStart;
	the(0x26, radeon::high(place)), the(0x25, low(place));
	the(0xe, follow | 0xa);
	put(reg(Timing, screen, 0x60), 0);
}

}
