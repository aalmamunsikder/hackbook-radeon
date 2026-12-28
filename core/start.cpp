#include "start.hpp"

namespace radeon {

// Where a register is: from which of its part's bases it is counted, and how far from there.
struct Register {
	uint32_t at;
	uint8_t base;
};

// Our part of the card's memory. The first 192 MB stay as they are: there lies the picture that the PC's start left on the screen.
static constexpr uint64_t Ours = 192 << 20;
static constexpr uint32_t Table = 0;      // the address table: 512 MB in pages of 4 KB, 8 bytes each
static constexpr uint32_t Loader = 1 << 20, LoaderSize = 1 << 20;
static constexpr uint32_t Pieces = 2 << 20, PiecesEnd = 6 << 20;
static constexpr uint32_t SecurityRing = PiecesEnd, SecurityRingSize = 0x1000, SecurityOrder = SecurityRing + 0x1000, SecurityDone = SecurityRing + 0x2000;
static constexpr uint32_t PowerTable = SecurityRing + 0x10000, Spare = SecurityRing + 0x20000;
static constexpr uint32_t SchedulerList = Spare + 0x1000, DrawList = Spare + 0x2000, SchedulerEnd = Spare + 0x3000, Test = Spare + 0x4000;
static constexpr uint32_t Rings = SecurityRing + 0x30000, RingSize = 0x2000, OursSize = 7 << 20;
// The addresses at which the card sees the PC's memory.
static constexpr uint64_t PcStart = 0x7fff00000000;
static constexpr uint32_t PcMemory = 512 << 20, Page = 0x1000;
// The pages of the PC's memory: pointers and answers, two for the first copy, and one for whatever leads nowhere.
static constexpr uint32_t Words = 0, From = Page, To = 2 * Page, Lost = 7;
enum Queue : uint32_t { Copy0, Copy1, Scheduler, Draw };
static constexpr uint32_t Bells[] {0x200, 0x214, 0x18, 0x116};
static constexpr uint32_t readAt(uint32_t queue) { return Words + queue * 0x20; }
static constexpr uint32_t writtenAt(uint32_t queue) { return Words + queue * 0x20 + 8; }
static constexpr uint32_t answerAt(uint32_t queue) { return Words + 0x200 + queue * 0x20; }

static uint32_t low(uint64_t value) { return static_cast<uint32_t>(value); }
static uint32_t high(uint64_t value) { return static_cast<uint32_t>(value >> 32); }

// Registers of the bus and of others that are not in a list below.
static constexpr uint32_t MemorySize = 0xde3, Flush = 0x1fc00, PowerFlags = 0xec400a, Window = 0x40000;
static constexpr Register FlushPlace {0x12d, 2}, BellsOn {0xc0, 2}, BellsDraw {0x4f7640, 3}, BellsCopy {0x4f7642, 3}, BellsScheduler {0x4f7643, 3};
static constexpr Register FarIndex {0, 1}, FarData {1, 1}, RomStart {0xcc23, 5};
static constexpr Register RomIndex {0xe4, 0}, RomData {0xe5, 0};
static constexpr Register LoaderOrder {0x63, 0}, LoaderPlace {0x64, 0}, Alive {0x91, 0}, SecurityVersion {0x7a, 0}, RingOrder {0x80, 0}, RingFilled {0x83, 0}, RingPlace {0x85, 0};
static constexpr Register PowerOrder {0x282, 0}, PowerValue {0x292, 0}, PowerAnswer {0x29a, 0};

// Tables of the card's BIOS.
static constexpr uint32_t BoardValues = 2, BoardSize = 488, AboutItself = 4;

// One memory unit serves the 3D part and the copy engines, the other one everything else.
struct Hub {
	const char *name;
	uint32_t table, start, end, first, agp, low, high, spare, lost, fault, fault2, access, cache, cache2, cache3, cache4, cache5, context, identity, busy, ask, done, range;
	uint32_t extra;   // only the second one needs this, and a word with everybody before it forgets addresses
};
static constexpr Hub Others {"the memory unit", 0x72b, 0x74b, 0x76b, 0x86c, 0x870, 0x871, 0x872, 0x858, 0x68f, 0x688, 0x689, 0x873, 0x680, 0x681, 0x682, 0x698, 0x69e, 0x6c0, 0x692, 0x6d1, 0x6e3, 0x6f5, 0x707, 0x69b};
static constexpr Hub Graphics {"the 3D part's memory unit", 0x16f3, 0x1713, 0x1733, 0x1678, 0x167c, 0x167d, 0x167e, 0x15a8, 0x15cb, 0x15c4, 0x15c5, 0x167f, 0x15bc, 0x15bd, 0x15be, 0x15d4, 0x15da, 0x1688, 0x15ce, 0x1699, 0x16ab, 0x16bd, 0x16cf, 0};
static constexpr uint32_t Contexts = 16, Askers = 18, Asker = 17, PhysicalStart = 0x857;

// The 3D part.
static constexpr Register Busy {0xf40, 0}, Loaded {0x4e82, 1}, Spread {0x13de, 0}, Choice {0x900, 1}, Patience {0xda0, 0}, TextureCache {0x19a2, 1};
static constexpr Register ShaderMemory {0x9e4, 1}, ShaderBases {0x9e3, 1}, Measuring {0x982, 1}, Keeping {0x4c80, 1}, WhoSchedules {0x98a, 1}, Errors {0x1e1f, 0};
static constexpr Register FetchStart {0x1e44, 0}, FetchStartHigh {0x1e59, 0}, DrawStart {0x1e45, 0}, DrawStartHigh {0x1e79, 0}, ComputeStart {0x2900, 1}, ComputeStartHigh {0x2938, 1};
static constexpr Register DrawControl {0x803, 1}, ComputeControl {0x2904, 1}, SchedulerControl {0x2807, 1}, SchedulerStart {0x2800, 1}, SchedulerStartHigh {0x289d, 1};
static constexpr Register Interrupts {0x1e0a, 0}, BellRange {0x1dfa, 0}, Scratch {0x2040, 1}, Contexts3D {0x1e4e, 0}, Device {0x1deb, 0};
static constexpr Register QueueUser {0x1fac, 0}, QueueBell {0x1fb8, 0}, QueueList {0x1fa9, 0}, QueueListControl {0x1fcb, 0}, QueueRing {0x1fb1, 0}, QueueRead {0x1fb4, 0}, QueueControl {0x1fba, 0}, QueueWritten {0x1fb6, 0}, QueueState {0x1fad, 0}, QueueOn {0x1fab, 0}, QueueOff {0x1fc1, 0};
// The first copy engine; the second one has the same registers 0x600 further, apart from the one that halts it.
static constexpr uint32_t NextCopy = 0x600, CopyWait = 0x22, CopyWatch = 0x2e, CopyReach = 0x3c, CopyPage = 0x3f, CopyRing = 0x80, CopyLists = 0x8a, CopyBell = 0x92, CopyBellPlace = 0xab, CopyPoll = 0xb2, CopySmaller = 0xb5;
static constexpr Register CopyHalt {0x589a, 1};
static constexpr uint32_t NextHalt = 0x20;

const char *name(FileName file) {
	static const char *const names[] {"psp_13_0_7_sos.bin", "smu_13_0_7.bin", "sdma_6_0_2.bin", "gc_11_0_2_pfp.bin", "gc_11_0_2_me.bin", "gc_11_0_2_mec.bin",
		"gc_11_0_2_mes_2.bin", "gc_11_0_2_mes1.bin", "gc_11_0_2_imu.bin", "gc_11_0_2_rlc.bin"};
	return file < Files ? names[file] : "?";
}

// A word of a firmware file. Outside of the file there are zeros.
uint32_t File::word(size_t at) const {
	if (!data || at > size || size - at < 4) return 0;
	return static_cast<uint32_t>(data[at]) | static_cast<uint32_t>(data[at + 1]) << 8 | static_cast<uint32_t>(data[at + 2]) << 16 | static_cast<uint32_t>(data[at + 3]) << 24;
}

// ---- What is in the firmware files ----

enum Loaders : uint32_t { System = 1, Driver = 2, Keys = 3, List = 4, Versions = 5 };
static constexpr struct { uint32_t kind, order; } LoaderPieces[] {
	{Keys, 0x80000}, {Versions, 0x10000000}, {Driver, 0x10000}, {7, 0xb0000}, {8, 0xd0000}, {9, 0xc0000}, {10, 0xe0000}, {11, 0xf0000}, {System, 0x20000}};
// Kind, file, and where its place and its size are written; `add`: one more size to add to the place.
static constexpr struct { uint8_t kind, file, place, size, add; } Programs[] {
	{71, CopyFile, 24, 36, 0}, {72, CopyFile, 48, 52, 0}, {87, FetchFile, 24, 36, 0}, {88, DrawFile, 24, 36, 0}, {89, ComputeFile, 24, 36, 0},
	{90, FetchFile, 48, 44, 0}, {91, FetchFile, 48, 44, 0}, {92, DrawFile, 48, 44, 0}, {93, DrawFile, 48, 44, 0},
	{94, ComputeFile, 48, 44, 0}, {95, ComputeFile, 48, 44, 0}, {96, ComputeFile, 48, 44, 0}, {97, ComputeFile, 48, 44, 0},
	{33, SchedulerFile, 40, 36, 0}, {34, SchedulerFile, 52, 48, 0}, {81, QueueFile, 40, 36, 0}, {82, QueueFile, 52, 48, 0},
	{68, WakeFile, 24, 32, 0}, {69, WakeFile, 24, 40, 32}, {22, KeeperFile, 120, 116, 0}, {20, KeeperFile, 136, 132, 0}, {21, KeeperFile, 152, 148, 0},
	{26, KeeperFile, 160, 156, 0}, {48, KeeperFile, 168, 164, 0}, {25, KeeperFile, 184, 180, 0}, {7, KeeperFile, 200, 196, 0}, {8, KeeperFile, 24, 20, 0},
};

// A piece of the security processor's file. False: it is not in there, or leads out of the file.
static bool find(const File &file, uint32_t kind, uint32_t &place, uint32_t &size) {
	for (uint32_t i = 0; i < file.word(32) && i < 32; i++)
		if (file.word(36 + i * 16) == kind) {
			place = file.word(24) + file.word(44 + i * 16), size = file.word(48 + i * 16);
			return file.has(place, size) && size <= LoaderSize;
		}
	return false;
}

// Is everything there that we will give to the card? A start that breaks off halfway can only be repeated after the PC was off.
static bool whole(const File (&files)[Files]) {
	uint32_t place, size, all = (files[PowerFile].word(20) + Page - 1) & ~(Page - 1);
	static constexpr Loaders needed[] {System, Driver, Keys, List};
	for (auto kind : needed)
		if (!find(files[SecurityFile], kind, place, size)) return false;
	for (auto &piece : Programs) {
		auto &file = files[piece.file];
		size = file.word(piece.size);
		if (!size && piece.kind == 22) continue;
		if (!file.has(file.word(piece.place) + (piece.add ? file.word(piece.add) : 0), size)) return false;
		all += (size + Page - 1) & ~(Page - 1);
	}
	return all <= PiecesEnd - Pieces;
}

// ---- Registers ----

uint32_t Start::at(const Part *part, const Register &place) const { return part->base[place.base] + place.at; }

uint32_t Start::get(uint32_t reg) const {
	if (reg < Window) return host.bus.read(host.bus.card, reg);
	put(at(bus, FarIndex), reg * 4);
	get(at(bus, FarIndex));
	return get(at(bus, FarData));
}

void Start::put(uint32_t reg, uint32_t value) const {
	if (reg < Window) return host.bus.write(host.bus.card, reg, value);
	put(at(bus, FarIndex), reg * 4);
	get(at(bus, FarIndex));
	put(at(bus, FarData), value);
}

Answer Start::waitFor(uint32_t reg, uint32_t mask, uint32_t want, uint32_t milliseconds) const {
	for (uint32_t i = 0; i < 100 + milliseconds; i++) {
		auto value = get(reg);
		if (value == 0xffffffff && get(MemorySize) == 0xffffffff) return Answer::NoCard;
		if ((value & mask) == want) return Answer::Ok;
		pause(i < 100 ? 10 : 1000);
	}
	return Answer::TooLate;
}

void Start::choose(uint32_t engine, uint32_t pipe, uint32_t user) const { put(at(graphics, Choice), pipe | engine << 2 | user << 4); }

// ---- The card's memory ----

uint64_t Start::address(uint32_t place) const { return cardStart + Ours + place; }
void Start::word(uint32_t place, uint32_t value) const { reinterpret_cast<volatile uint32_t *>(host.window + Ours)[place / 4] = value; }
uint32_t Start::word(uint32_t place) const { return reinterpret_cast<volatile uint32_t *>(host.window + Ours)[place / 4]; }

void Start::fill(uint32_t place, size_t size) const {
	for (size_t i = 0; i < size; i += 4) word(place + static_cast<uint32_t>(i), 0);
}

void Start::copy(uint32_t place, const uint8_t *from, size_t size) const {
	File file {from, size};
	for (size_t i = 0; i + 4 <= size; i += 4) word(place + static_cast<uint32_t>(i), file.word(i));
	if (size % 4) {
		uint32_t rest = 0;
		for (size_t i = 0; i < size % 4; i++) rest |= static_cast<uint32_t>(from[size - size % 4 + i]) << (8 * i);
		word(place + static_cast<uint32_t>(size & ~static_cast<size_t>(3)), rest);
	}
}

void Start::arrive() const {
	__sync_synchronize();
	put(Flush, 0);
	get(Flush);
}

Answer Start::forget(const Hub &hub, const Part *part) const {
	auto base = part->base[0];
	arrive();
	if (hub.extra) {
		auto answer = waitFor(base + hub.busy + Asker, 1, 1, 100);
		if (answer != Answer::Ok) return answer;
	}
	put(base + hub.ask + Asker, 0x00f80001);   // everything of user 0
	auto answer = waitFor(base + hub.done + Asker, 1, 1, 100);
	if (hub.extra) {
		put(base + hub.busy + Asker, 0);
		change(base + hub.extra, 0, 1u << 25);
		get(base + hub.extra);
	}
	return answer;
}

// ---- The steps ----

Answer Start::run() {
	struct { const char *name; Answer (Start::*step)(); } steps[] {
		{"looking at the card", &Start::look}, {"the security processor", &Start::secure}, {"the firmware", &Start::firmware},
		{"the power processor", &Start::powerUp}, {"waking the 3D part", &Start::wake}, {"preparing the 3D part", &Start::prepare},
		{"the queues", &Start::queues}, {"the copy engines", &Start::copyEngines}, {"the first copy", &Start::firstCopy},
		{"the first order of the 3D part", &Start::firstOrder},
	};
	for (auto &one : steps) {
		step = one.name;
		auto answer = (this->*one.step)();
		if (answer != Answer::Ok && get(MemorySize) == 0xffffffff) answer = Answer::NoCard;   // whatever it looked like
		tell(step, static_cast<uint32_t>(answer));
		if (answer != Answer::Ok) return answer;
	}
	return Answer::Ok;
}

// Everything that can be checked before the card is changed.
Answer Start::look() {
	if (!chip.known()) return Answer::WrongChip;
	bus = chip.find(Kind::Bus), memory = chip.find(Kind::Memory), security = chip.find(Kind::Security);
	power = chip.find(Kind::Power), pins = chip.find(Kind::PowerPins), graphics = chip.find(Kind::Graphics);
	if (!bus || bus->bases < 6 || !memory || !memory->bases || !security || !security->bases || !power || !power->bases || !pins || !pins->bases ||
		!graphics || graphics->bases < 2) return Answer::BadTable;
	for (auto &file : host.files)   // the size of the file is written in it, and its version in the two halves of the third word
		if (!file.data || file.size < 64 || file.word(0) != file.size || !file.has(file.word(24), file.word(20))) return Answer::BadFirmware;
	if (host.files[KeeperFile].word(8) >> 16 < 3 || (host.files[KeeperFile].word(8) & 0xffff) != 2 || !whole(host.files)) return Answer::BadFirmware;
	if (host.windowSize < Ours + OursSize || (static_cast<uint64_t>(chip.memory) << 20) < 1024ull << 20) return Answer::NoWindow;
	if (get(MemorySize) == 0xffffffff) return Answer::NoCard;
	if (get(at(security, Alive))) return Answer::StillRunning;
	if (auto table = biosTable(BoardValues)) {
		if (half(table) < BoardSize + 4) return Answer::NoBoard;
	} else {
		return Answer::NoBoard;
	}

	cardStart = static_cast<uint64_t>(get(memory->base[0] + Others.first) & 0xffffff) << 24;
	cardEnd = (static_cast<uint64_t>(get(memory->base[0] + Others.first + 1) & 0xffffff) << 24) + 0xffffff;
	offset = static_cast<uint64_t>(get(memory->base[0] + PhysicalStart) & 0xffffff) << 24;
	if (cardEnd <= cardStart || cardEnd - cardStart + 1 < static_cast<uint64_t>(chip.memory) << 20) return Answer::NoMemory;

	touched = true;
	put(at(bus, FlushPlace), 0x7f000);   // from now on one can wait for writes to arrive
	put(at(bus, FlushPlace) + 1, 0x7f004);
	put(at(bus, BellsOn), 1);
	fill(0, Rings + 4 * RingSize);

	// The address table: only our few pages of the PC's memory are in it, everything else leads nowhere.
	static constexpr uint64_t Uncached = 3ull << 48, Rights = 0x77;   // valid, of the PC, kept in step with its caches, may be run, read and written
	for (uint32_t i = 0; i < Host::Pages; i++) {
		auto entry = (host.pages[i] & 0xfffffffff000) | Uncached | Rights;
		word(Table + i * 8, low(entry));
		word(Table + i * 8 + 4, high(entry));
	}
	for (uint32_t i = 0; i < Host::Pages * Page; i += 4) *pcWord(i) = 0;
	step = Others.name;
	auto answer = memoryUnit(Others, memory);
	put(at(graphics, Measuring), 0xf);
	return answer;
}

Answer Start::memoryUnit(const Hub &hub, const Part *part) {
	auto base = part->base[0];
	auto two = [&](uint32_t reg, uint64_t value) { put(base + reg, low(value)), put(base + reg + 1, high(value)); };
	auto physical = [&](uint32_t place) { return offset + Ours + place; };
	two(hub.table, physical(Table) | 1);
	two(hub.start, PcStart >> 12);
	two(hub.end, (PcStart + PcMemory - 1) >> 12);
	put(base + hub.agp, 0);            // a second way to the PC's memory, without a table: closed
	put(base + hub.agp - 1, 0xffffff);
	put(base + hub.agp - 2, 0);
	put(base + hub.low, low(cardStart >> 18));
	put(base + hub.high, low(cardEnd >> 18));
	two(hub.spare, physical(Spare) >> 12);
	two(hub.lost, (host.pages[Lost] & ~0xfffull) >> 12);   // where wrong addresses lead
	change(base + hub.fault2, 0, 1 << 18);
	change(base + hub.access, 0x3ff8, 0x1859);
	change(base + hub.cache, 0x03fc0902, 0x00080801);
	change(base + hub.cache2, 0, 3);
	put(base + hub.cache3, 0x80130009);
	put(base + hub.cache4, 1);
	put(base + hub.cache5, 0x3fe0);
	change(base + hub.context, 0x86, 1);
	two(hub.identity, 0xfffffffffull);
	two(hub.identity + 2, 0);
	two(hub.identity + 4, 0);
	for (uint32_t i = 1; i < Contexts; i++) {   // for programs, later: their tables have four levels
		change(base + hub.context + i, 0xfe, 0x00555407);
		two(hub.start + i * 2, 0);
		two(hub.end + i * 2, 0xfffffffffull);
	}
	for (uint32_t i = 0; i < Askers; i++) two(hub.range + i * 2, 0x1fffffffffull);
	hubs[&hub == &Graphics] = true;
	if (&hub == &Graphics) change(at(graphics, Errors), 0, 1 << 15);   // a wrong address must not stop everything
	change(base + hub.fault, 0, 0x1ffc);
	return forget(hub, part);
}

// ---- The security processor: nothing runs on the card that it has not checked ----

Answer Start::load(uint32_t order, const uint8_t *data, size_t size) const {
	auto answer = waitFor(at(security, LoaderOrder), 0xffffffff, 0x80000000, 1000);
	if (answer != Answer::Ok) return answer;
	fill(Loader, LoaderSize);
	copy(Loader, data, size);
	arrive();
	put(at(security, LoaderPlace), low(address(Loader) >> 20));
	put(at(security, LoaderOrder), order);
	return Answer::Ok;
}

Answer Start::secure() {
	auto &file = host.files[SecurityFile];
	for (auto &piece : LoaderPieces) {
		uint32_t place = 0, size = 0;
		// AMD's own driver gives the keys once more where the table of versions belongs. All cards run with that, so we do the same.
		if (!find(file, piece.kind == Versions ? static_cast<uint32_t>(Keys) : piece.kind, place, size)) {
			if (piece.kind <= Keys) return Answer::BadFirmware;
			continue;   // not every chip has all of them
		}
		auto answer = load(piece.order, file.data + place, size);
		if (answer != Answer::Ok) return answer;
	}
	pause(20000);
	auto alive = at(security, Alive);
	for (uint32_t i = 0; !get(alive); i++) {
		if (i == 5000) return Answer::TooLate;
		pause(1000);
	}
	securityVersion = get(at(security, SecurityVersion));
	if (get(alive) == 0xffffffff) return Answer::NoCard;

	// From here on it takes orders from a ring in memory.
	auto answer = waitFor(at(security, RingOrder), 0x80000000, 0x80000000, 1000);
	if (answer != Answer::Ok) return answer;
	put(at(security, RingPlace), low(address(SecurityRing)));
	put(at(security, RingPlace) + 1, high(address(SecurityRing)));
	put(at(security, RingPlace) + 2, SecurityRingSize);
	put(at(security, RingOrder), 2 << 16);
	pause(20000);
	answer = waitFor(at(security, RingOrder), 0x8000ffff, 0x80000000, 1000);
	secured = answer == Answer::Ok;
	return answer;
}

// One order: `words` begin where the values of the order are.
Answer Start::order(const uint32_t *words, size_t count, uint32_t *back) {
	static constexpr uint32_t Frame = 16, Kind = 8, Values = 28, Status = 864;
	fill(SecurityOrder, 1024);
	word(SecurityOrder + Kind, words[0]);
	for (size_t i = 1; i < count; i++) word(SecurityOrder + Values + static_cast<uint32_t>(i - 1) * 4, words[i]);
	auto filled = get(at(security, RingFilled)) % (SecurityRingSize / 4);
	auto frame = SecurityRing + filled * 4;
	fill(frame, Frame * 4);
	word(frame, low(address(SecurityOrder)));
	word(frame + 4, high(address(SecurityOrder)));
	word(frame + 12, low(address(SecurityDone)));
	word(frame + 16, high(address(SecurityDone)));
	word(frame + 20, ++sent);
	arrive();
	put(at(security, RingFilled), (filled + Frame) % (SecurityRingSize / 4));
	for (uint32_t i = 0; word(SecurityDone) != sent; i++) {
		if (i == 10000) return get(MemorySize) == 0xffffffff ? Answer::NoCard : Answer::TooLate;
		pause(1000);
	}
	// Some versions leave something here though all went well, and AMD's driver goes on too. What counts is whether the card runs later.
	if (auto status = word(SecurityOrder + Status)) tell("the security processor's remark", status);
	if (back) *back = word(SecurityOrder + Status + 16);
	return Answer::Ok;
}

Answer Start::firmware() {
	auto &file = host.files[SecurityFile];
	auto &power = host.files[PowerFile];
	auto give = [&](uint32_t kind, const File &from, uint32_t place, uint32_t size, uint32_t to) -> Answer {
		if (!from.has(place, size) || to > PiecesEnd || size > PiecesEnd - to) return Answer::BadFirmware;
		copy(to, from.data + place, size);
		uint32_t words[] {6, low(address(to)), high(address(to)), size, kind};
		return order(words, 5);
	};
	// The list of everything: from it, it finds out how much memory it needs for itself.
	uint32_t place = 0, size = 0, needs = 0;
	if (!find(file, List, place, size)) return Answer::BadFirmware;
	fill(Loader, LoaderSize);
	copy(Loader, file.data + place, size);
	uint32_t list[] {0x20, low(address(Loader)), high(address(Loader)), size};
	auto answer = order(list, 4, &needs);
	if (answer != Answer::Ok) return answer;

	// The power processor comes first: it has to be there when the other one takes its memory.
	auto to = Pieces;
	answer = give(18, power, power.word(24), power.word(20), to);
	if (answer != Answer::Ok) return answer;
	to += (power.word(20) + Page - 1) & ~(Page - 1);

	// Its memory: 64 MB before the end, where AMD's driver has it too. The very last piece belongs to the card itself; its BIOS says how much.
	static constexpr uint32_t Megabyte = 1 << 20;
	auto round = [](uint64_t size) { return (size + Megabyte - 1) & ~static_cast<uint64_t>(Megabyte - 1); };
	uint64_t end = static_cast<uint64_t>(chip.memory) << 20, keeps = 0, own = end - 64 * Megabyte;
	if (auto about = biosTable(AboutItself))
		if (half(about) >= 88 && (half(about + 2) & 0xff) == 3 && half(about + 2) >> 8 >= 4) keeps = round(static_cast<uint64_t>(half(about + 84) | half(about + 86) << 16) << 10);
	if (keeps < 16 * Megabyte) keeps = 16 * Megabyte;
	needs = static_cast<uint32_t>(round(needs));
	if (!needs || needs > 256 * Megabyte || keeps > 256 * Megabyte) return Answer::Refused;
	if (own + needs > end - keeps) own = end - keeps - needs;
	uint32_t reserve[] {5, low(cardStart + own), high(cardStart + own), needs, 2, low(offset + own), high(offset + own)};
	answer = order(reserve, 7);
	if (answer != Answer::Ok) return answer;
	reserved = true;

	for (auto &piece : Programs) {
		auto &from = host.files[piece.file];
		auto size = from.word(piece.size);
		if (!size && piece.kind == 22) continue;   // empty in this family
		answer = give(piece.kind, from, from.word(piece.place) + (piece.add ? from.word(piece.add) : 0), size, to);
		if (answer != Answer::Ok) return answer;
		to += (size + Page - 1) & ~(Page - 1);
	}
	uint32_t go[] {0x21};
	return order(go, 1);
}

// ---- The power processor: clocks, voltages, fans ----

Answer Start::ask(uint32_t message, uint32_t value, uint32_t *back) const {
	auto reply = at(power, PowerAnswer);
	if (powered) {
		auto answer = waitFor(reply, 0xffffffff, 1, 2000);   // the order before this one
		if (answer != Answer::Ok) return answer;
	}
	put(reply, 0);
	put(at(power, PowerValue), value);
	put(at(power, PowerOrder), message);
	for (uint32_t i = 0; i < 2100; i++) {
		if (auto said = get(reply)) {
			if (said == 0xffffffff) return Answer::NoCard;
			if (said != 1) tell("the power processor said no to order", message);
			if (back) *back = get(at(power, PowerValue));
			return said == 1 ? Answer::Ok : Answer::Refused;
		}
		pause(i < 100 ? 10 : 1000);
	}
	return Answer::TooLate;
}

uint32_t Start::rom(uint32_t place) const {
	put(at(pins, RomIndex), (get(at(bus, RomStart)) & 0x7f) + place);
	return get(at(pins, RomData));
}

uint32_t Start::half(uint32_t place) const { return rom(place & ~3u) >> (place & 2) * 8 & 0xffff; }

uint32_t Start::biosTable(uint32_t number) const {
	if (half(0) != 0xaa55) return 0;
	auto head = half(0x48);
	if (head & 1 || (half(head + 4) | half(head + 6) << 16) != 0x4d4f5441) return 0;   // "ATOM"
	auto tables = half(head + 32);
	if (!tables || tables & 1 || half(tables) < 4 + 2 * number + 2) return 0;
	auto table = half(tables + 4 + 2 * number);
	return table & 1 ? 0 : table;
}

// The voltages and other values of this board, out of the card's own BIOS: 488 bytes after a head of four.
Answer Start::board(uint32_t to) const {
	auto table = biosTable(BoardValues);
	if (!table || half(table) < BoardSize + 4) return Answer::NoBoard;
	uint32_t some = 0;
	for (uint32_t i = 0; i < BoardSize; i += 4) {
		auto value = half(table + 4 + i) | half(table + 6 + i) << 16;
		some |= value;
		word(to + i, value);
	}
	return some ? Answer::Ok : Answer::NoBoard;
}

Answer Start::powerUp() {
	auto answer = waitFor(PowerFlags, 1, 1, 1000);
	if (answer != Answer::Ok) return answer;
	answer = ask(3, 0, &powerInterface);
	if (answer != Answer::Ok) return answer;
	powered = true;
	if ((answer = ask(2, 0, &powerVersion)) != Answer::Ok) return answer;
	if (powerInterface != 0x35) tell("the power processor speaks another version", powerInterface);
	if ((answer = ask(0xe, high(address(PowerTable)))) != Answer::Ok) return answer;
	if ((answer = ask(0xf, low(address(PowerTable)))) != Answer::Ok) return answer;

	// It has a table for this chip, and the BIOS has the values of this board. Both together go back to it. Neither is guessed: with
	// anything missing we stop here, and the card stays at the speed that it had when the PC started.
	static constexpr uint32_t Its = 832, Size = 3972, Board = 3484, Speeds = 1232, Lanes = 1235, Clocks = 1238;
	if ((answer = ask(0x12, 1)) != Answer::Ok) return answer;
	uint32_t some = 0;
	for (uint32_t i = 0; i < Size; i += 4) {
		auto value = word(PowerTable + Its + i);
		some |= value + 1 > 1;
		word(PowerTable + i, value);
	}
	if (!some) return Answer::NoBoard;
	if ((answer = board(PowerTable + Board)) != Answer::Ok) return answer;
	arrive();
	if ((answer = ask(0x13, 0)) != Answer::Ok) return answer;

	// What it may switch on by itself: as AMD's driver has it, but without switching off the 3D part when it is idle (bit 19), because
	// that needs a list of registers to bring back, which we don't have yet.
	if ((answer = ask(5, 0x0001a3a4)) != Answer::Ok) return answer;
	if ((answer = ask(4, 0x71f67f7f)) != Answer::Ok) return answer;

	// The slot: no more than the PC can do.
	auto byte = [&](uint32_t place) { return word(PowerTable + (place & ~3u)) >> (place & 3) * 8 & 0xff; };
	uint32_t speed = host.speed ? host.speed - 1u : 0, lanes = host.lanes >= 16 ? 6 : host.lanes >= 12 ? 5 : host.lanes >= 8 ? 4 : host.lanes >= 4 ? 3 : host.lanes >= 2 ? 2 : 1;
	uint32_t steps = 0, topSpeed = 0, topLanes = 0;
	for (uint32_t i = 0; i < 3; i++)
		if (byte(Speeds + i) || byte(Lanes + i) || byte(Clocks + i * 2) || byte(Clocks + i * 2 + 1)) steps++, topSpeed = byte(Speeds + i), topLanes = byte(Lanes + i);
	if (topSpeed < speed) speed = topSpeed;
	if (topLanes < lanes) lanes = topLanes;
	for (uint32_t i = 0; i < steps; i++)
		if ((answer = ask(0x20, i << 16 | speed << 8 | lanes)) != Answer::Ok) return answer;

	if ((answer = ask(6, 0)) != Answer::Ok) return answer;
	uint32_t upper = 0, lower = 0;
	if ((answer = ask(0xd, 0, &upper)) != Answer::Ok) return answer;
	if ((answer = ask(0xc, 0, &lower)) != Answer::Ok) return answer;
	features = static_cast<uint64_t>(upper) << 32 | lower;
	return Answer::Ok;
}

// ---- The 3D part ----

Answer Start::wake() {
	auto answer = waitFor(at(graphics, Loaded), 0x80000000, 0x80000000, 1000);
	if (answer == Answer::Ok) answer = waitFor(at(graphics, Busy), 0xffffffff, 0, 1000);
	if (answer != Answer::Ok) return answer;
	if (!get(at(graphics, Spread))) return Answer::WrongResult;   // how its memory is spread: never 0

	// Tells each of its processors where its program begins, and starts it anew.
	auto begin = [&](FileName name, uint32_t engine, uint32_t pipes, const Register &start, const Register &startHigh, const Register &control, uint32_t reset) {
		auto &file = host.files[name];
		auto first = static_cast<uint64_t>(file.word(56)) << 32 | file.word(52);
		for (uint32_t pipe = 0; pipe < pipes; pipe++) {
			choose(engine, pipe);
			put(at(graphics, start), low(first >> 2));
			put(at(graphics, startHigh), high(first >> 2));
		}
		choose(0, 0);
		change(at(graphics, control), 0, reset);
		change(at(graphics, control), reset, 0);
	};
	begin(FetchFile, 0, 2, FetchStart, FetchStartHigh, DrawControl, 0xc0000);
	begin(DrawFile, 0, 2, DrawStart, DrawStartHigh, DrawControl, 0x300000);
	begin(ComputeFile, 1, 4, ComputeStart, ComputeStartHigh, ComputeControl, 0xf0000);

	return memoryUnit(Graphics, graphics);
}

Answer Start::prepare() {
	change(at(graphics, TextureCache), 0, 0x20000000);
	change(at(graphics, Patience), 0xff, 0xff);
	for (uint32_t user = 0; user < Contexts; user++) {   // how shaders see memory
		choose(0, 0, user);
		put(at(graphics, ShaderMemory), 0xc00c);
		if (user) put(at(graphics, ShaderBases), 0x20001000);
	}
	choose(0, 0);
	put(at(bus, BellsDraw), 0x30000007);
	put(at(bus, BellsScheduler), 0x3000000d);
	change(at(graphics, Keeping), 0, 3);
	return Answer::Ok;
}

static constexpr uint32_t packet(uint32_t order, uint32_t words) { return 3u << 30 | (words - 1) << 16 | order << 8; }
static constexpr uint32_t Nothing = 0xffff1000;

// Puts orders into a queue and rings its bell.
void Start::send(uint32_t queue, const uint32_t *words, size_t count) {
	bool copies = queue <= Copy1;
	auto ring = Rings + queue * RingSize;
	auto next = [&](uint32_t value) { word(ring + written[queue]++ * 4 % RingSize, value); };
	for (size_t i = 0; i < count; i++) next(words[i]);
	while (written[queue] % (copies ? 16 : 256)) next(copies ? 0 : Nothing);   // the card fetches whole pieces
	arrive();
	auto filled = static_cast<uint64_t>(written[queue]) * (copies ? 4 : 1);
	*pcWord(writtenAt(queue)) = low(filled);
	*pcWord(writtenAt(queue) + 4) = high(filled);
	__sync_synchronize();
	host.bell(host.bus.card, Bells[queue], filled);
}

Answer Start::waitWord(uint32_t place, uint32_t want) const {
	for (uint32_t i = 0; *pcWord(place) != want; i++) {
		if (i == 1100) return get(MemorySize) == 0xffffffff ? Answer::NoCard : Answer::TooLate;
		pause(i < 100 ? 10 : 1000);
	}
	__sync_synchronize();
	return Answer::Ok;
}

Answer Start::queues() {
	change(at(graphics, Interrupts), 0x3c0000, 0);   // nobody listens yet
	put(at(graphics, BellRange), Bells[Draw] * 4);
	put(at(graphics, BellRange) + 1, 0x7f8);
	put(at(graphics, BellRange) + 2, 0);
	put(at(graphics, BellRange) + 3, 0x450);
	change(at(graphics, ComputeControl), 0x400f0010, 0x3c000000);
	change(at(graphics, DrawControl), 0x14000000, 0);
	auto answer = waitFor(at(graphics, Busy), 0xffffffff, 0, 100);
	if (answer != Answer::Ok) return answer;

	// The scheduler has two pipes: one hands out time, the other one (ours here) switches queues on and off.
	change(at(graphics, SchedulerControl), 0, 0x30000);
	for (uint32_t pipe = 0; pipe < 2; pipe++) {
		auto &file = host.files[pipe ? QueueFile : SchedulerFile];
		auto first = static_cast<uint64_t>(file.word(60)) << 32 | file.word(56);
		choose(3, pipe);
		put(at(graphics, SchedulerStart), low(first >> 2));
		put(at(graphics, SchedulerStartHigh), high(first >> 2));
	}
	choose(0, 0);
	put(at(graphics, SchedulerControl), 0x0c000000);
	running = true;
	pause(500);
	change(at(graphics, WhoSchedules), 0xff, 0x80 | 3 << 5 | 1 << 3);

	auto pc = [](uint32_t place) { return PcStart + place; };
	auto ring = [&](uint32_t queue) { return address(Rings + queue * RingSize) >> 8; };
	auto pair = [&](uint32_t list, uint32_t index, uint64_t value) { word(list + index * 4, low(value)), word(list + index * 4 + 4, high(value)); };
	static constexpr uint32_t Size = 10;   // two to the power of this plus one: words in the ring

	// The scheduler's own queue: described in memory, and the same once more in registers.
	struct { uint32_t index, value; } const own[] {
		{0, 0xc0310800}, {11, 1}, {23, 0xffffffff}, {24, 0xffffffff}, {26, 0xffffffff}, {27, 0xffffffff}, {32, 7}, {130, 1}, {132, 0x0be05501},
		{143, 0x40000000 | Bells[Scheduler] << 2}, {145, 0xd8308000 | Size}, {149, 0x00300000}, {162, 0x100}, {167, 8}};
	for (auto &one : own) word(SchedulerList + one.index * 4, one.value);
	pair(SchedulerList, 128, address(SchedulerList));
	pair(SchedulerList, 136, ring(Scheduler));
	pair(SchedulerList, 139, pc(readAt(Scheduler)));
	pair(SchedulerList, 141, pc(writtenAt(Scheduler)));
	pair(SchedulerList, 165, address(SchedulerEnd) >> 8);
	arrive();
	choose(3, 1);
	auto two = [&](const Register &reg, uint64_t value) { put(at(graphics, reg), low(value)), put(at(graphics, reg) + 1, high(value)); };
	change(at(graphics, QueueUser), 0xf, 0);
	change(at(graphics, QueueBell), 0x40000000, 0);
	two(QueueList, address(SchedulerList));
	put(at(graphics, QueueListControl), 0);
	two(QueueRing, ring(Scheduler));
	two(QueueRead, pc(readAt(Scheduler)));
	put(at(graphics, QueueControl), 0xd8308000 | Size);
	two(QueueWritten, pc(writtenAt(Scheduler)));
	put(at(graphics, QueueBell), 0x40000000 | Bells[Scheduler] << 2);
	put(at(graphics, QueueState), 0x0be05501);
	put(at(graphics, QueueOn), 1);
	choose(0, 0);

	// The queue for drawing: only described. The scheduler switches it on.
	struct { uint32_t index, value; } const draw[] {
		{130, 1}, {135, 0xa01}, {143, 0x40000000 | Bells[Draw] << 2}, {145, 0x00a00000 | Size | (Size - 2) << 8}, {162, 0x100}};
	for (auto &one : draw) word(DrawList + one.index * 4, one.value);
	pair(DrawList, 128, address(DrawList));
	pair(DrawList, 136, ring(Draw));
	pair(DrawList, 139, pc(readAt(Draw)));
	pair(DrawList, 141, pc(writtenAt(Draw)));
	put(at(graphics, Scratch), 0);
	uint32_t orders[] {
		packet(0xa0, 7), 0xa0000, 0, 0, 0, 0, 0, 0,                                              // no queues for computing yet
		packet(0xa2, 6), 0x30000000, Bells[Draw] << 2, low(address(DrawList)), high(address(DrawList)), low(pc(writtenAt(Draw))), high(pc(writtenAt(Draw))),
		packet(0x37, 4), 1 << 16, at(graphics, Scratch), 0, 0x600d0001,
	};
	send(Scheduler, orders, sizeof(orders) / 4);
	auto done = waitFor(at(graphics, Scratch), 0xffffffff, 0x600d0001, 1000);
	put(at(graphics, Contexts3D), 7);
	put(at(graphics, Device), 1);
	return done;
}

Answer Start::copyEngines() {
	auto pc = [](uint32_t place) { return PcStart + place; };
	for (uint32_t i = 0; i < 2; i++) change(at(graphics, CopyHalt) + i * NextHalt, 1, 0);
	for (uint32_t i = 0; i < 2; i++) {
		auto base = graphics->base[0] + i * NextCopy;
		auto ring = address(Rings + (Copy0 + i) * RingSize);
		put(base + CopyWait, 0);
		change(base + CopyRing, 0x3e, 0x00800000 | 11 << 1);   // two to the power of 11 words; only for the driver
		for (uint32_t reg = 3; reg < 7; reg++) put(base + CopyRing + reg, 0);
		put(base + CopyPoll + 1, low(pc(writtenAt(Copy0 + i))));
		put(base + CopyPoll, high(pc(writtenAt(Copy0 + i))));
		put(base + CopyRing + 8, high(pc(readAt(Copy0 + i))));
		put(base + CopyRing + 9, low(pc(readAt(Copy0 + i))));
		put(base + CopyRing + 1, low(ring >> 8));
		put(base + CopyRing + 2, high(ring >> 8));
		put(base + CopySmaller, 1);
		put(base + CopyRing + 5, 0);
		put(base + CopyRing + 6, 0);
		change(base + CopyBell, 0, 1 << 28);
		change(base + CopyBellPlace, 0x0ffffffc, Bells[Copy0 + i] << 2);
		if (!i) change(at(bus, BellsCopy), 0xf1ffffbf, 0x3051001d);
		put(base + CopySmaller, 0);
		change(base + CopyWatch, 0xff, 1);
		change(base + CopyReach, 0x61f, 0x609);
		change(base + CopyPage, ~0x00ff0fffu, 0x0100e000);
		change(at(graphics, CopyHalt) + i * NextHalt, 0x2001, 0);
		change(base + CopyRing, 0x100, 0x1801);
		change(base + CopyLists, 0, 1);
	}
	// Each of them writes one word into the PC's memory.
	for (uint32_t i = 0; i < 2; i++) {
		auto to = pc(answerAt(Copy0 + i));
		uint32_t orders[] {2, low(to), high(to), 0, 0x600d0010 + i};
		send(Copy0 + i, orders, 5);
	}
	for (uint32_t i = 0; i < 2; i++) {
		auto answer = waitWord(answerAt(Copy0 + i), 0x600d0010 + i);
		if (answer != Answer::Ok) return answer;
	}
	return Answer::Ok;
}

// A page goes from the PC to the card and back to another place: both ways through the address table.
Answer Start::firstCopy() {
	for (uint32_t i = 0; i < Page; i += 4) *pcWord(From + i) = 0x9e3779b9u * (i + 4);
	__sync_synchronize();
	auto done = PcStart + answerAt(Copy0) + 8, from = PcStart + From, to = PcStart + To, card = address(Test);
	uint32_t orders[] {
		1, Page - 1, 0, low(from), high(from), low(card), high(card),
		1, Page - 1, 0, low(card), high(card), low(to), high(to),
		0x30005, low(done), high(done), 0x600d0020,
	};
	send(Copy0, orders, sizeof(orders) / 4);
	auto answer = waitWord(answerAt(Copy0) + 8, 0x600d0020);
	if (answer != Answer::Ok) return answer;
	for (uint32_t i = 0; i < Page; i += 4)
		if (*pcWord(To + i) != 0x9e3779b9u * (i + 4) || word(Test + i) != 0x9e3779b9u * (i + 4)) return Answer::WrongResult;
	return Answer::Ok;
}

// The 3D part writes a register, and then into the PC's memory that everything before is done.
Answer Start::firstOrder() {
	put(at(graphics, Scratch), 0);
	auto done = PcStart + answerAt(Draw);
	uint32_t orders[] {
		packet(0x79, 2), Scratch.at - 0x2000, 0x600d0030,
		packet(0x49, 7), 0x06603514, 1u << 29, low(done), high(done), 0x600d0031, 0, 0,
	};
	send(Draw, orders, sizeof(orders) / 4);
	auto answer = waitWord(answerAt(Draw), 0x600d0031);
	if (answer != Answer::Ok) return answer;
	return get(at(graphics, Scratch)) == 0x600d0030 ? Answer::Ok : Answer::WrongResult;
}

// ---- The end ----

void Start::stop() {
	if (!touched || get(MemorySize) == 0xffffffff) return;   // nothing was changed, or nobody is there
	touched = false;
	if (running) {
		if (written[Scheduler]) {   // takes the queue for drawing away
			uint32_t orders[] {packet(0xa3, 5), 0x30000001, Bells[Draw] << 2, 0, 0, 0};
			put(at(graphics, Scratch), 0);
			uint32_t last[] {packet(0x37, 4), 1 << 16, at(graphics, Scratch), 0, 0x600d0040};
			send(Scheduler, orders, 6);
			send(Scheduler, last, 5);
			waitFor(at(graphics, Scratch), 0xffffffff, 0x600d0040, 1000);
		}
		for (uint32_t i = 0; i < 2; i++) {
			auto base = graphics->base[0] + i * NextCopy;
			change(base + CopyRing, 1, 0);
			change(base + CopyLists, 1, 0);
			change(at(graphics, CopyHalt) + i * NextHalt, 0, 1);
		}
		choose(3, 1);
		if (get(at(graphics, QueueOn)) & 1) {
			put(at(graphics, QueueOff), 1);
			waitFor(at(graphics, QueueOn), 1, 0, 100);
		}
		put(at(graphics, QueueBell), 0);
		choose(0, 0);
		change(at(graphics, SchedulerControl), 0x0c000000, 0x40030010);
		change(at(graphics, DrawControl), 0, 0x14000000);
		change(at(graphics, ComputeControl), 0x3c000000, 0x400f0010);
		running = false;
	}
	auto close = [&](const Hub &hub, const Part *part) {
		for (uint32_t i = 0; i < Contexts; i++) put(part->base[0] + hub.context + i, 0);
		change(part->base[0] + hub.access, 0x41, 0);
		change(part->base[0] + hub.cache, 1, 0);
		put(part->base[0] + hub.cache3, 0);
	};
	if (hubs[1]) close(Graphics, graphics);
	if (powered) ask(0x2e, 0);
	if (reserved) {
		uint32_t back[] {7};
		order(back, 1);
	}
	if (secured) {
		put(at(security, RingOrder), 3 << 16);
		pause(20000);
		waitFor(at(security, RingOrder), 0x80000000, 0x80000000, 1000);
	}
	if (hubs[0]) close(Others, memory);
	put(at(bus, BellsOn), 0);
	hubs[0] = hubs[1] = powered = reserved = secured = false;
}

}
