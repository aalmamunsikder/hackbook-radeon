// Runs the real driver source against Apple's real drivers, on Linux: `kext/test/run.sh`.
// After the changes, Apple's own functions are asked what they do with every card of the RX 6000 series.
#include "../driver.cpp"
#include <fcntl.h>
#include <fstream>
#include <functional>
#include <set>
#include <sstream>
#include <sys/mman.h>
#include <sys/wait.h>
#include <unistd.h>

std::map<std::string, uint64_t> names;
struct Range { uint64_t from {~0ull}, to {0}; };
static std::map<std::string, Range> ranges;
static constexpr uint64_t Base = 0x40000000;
static size_t length;
static int faults;

static void check(bool good, const char *what) {
	printf("  %s %s\n", good ? "ok  " : "BAD ", what);
	faults += !good;
}
void jump(uint64_t from, const void *to) {
	auto at = reinterpret_cast<uint8_t *>(from);
	auto distance = static_cast<int32_t>(reinterpret_cast<uint64_t>(to) - from - 5);
	at[0] = 0xe9;
	memcpy(at + 1, &distance, 4);
}
template <typename T> static T *apple(const char *name) {
	auto at = names.find(name);
	if (at == names.end()) { printf("BAD  %s is missing\n", name); exit(2); }
	return reinterpret_cast<T *>(at->second);
}

static void unexpected() { printf("BAD  Apple's code called a part of the kernel that the test does not have\n"); exit(3); }
static void nothing() {}
static void *copy(void *to, const void *from, size_t size) { return memmove(to, from, size); }
static void clear(void *at, size_t size) { memset(at, 0, size); }

static void open(const char *folder) {
	auto file = ::open((std::string(folder) + "/image.bin").c_str(), O_RDONLY);
	length = static_cast<size_t>(lseek(file, 0, SEEK_END));
	auto at = mmap(reinterpret_cast<void *>(Base), length, PROT_READ | PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_FIXED_NOREPLACE, file, 0);
	if (file < 0 || at != reinterpret_cast<void *>(Base)) { perror("image.bin"); exit(2); }
	std::ifstream list(std::string(folder) + "/image.txt");
	for (std::string line; std::getline(list, line);) {
		std::istringstream words(line);
		std::string kext, name;
		uint64_t address;
		words >> kext >> std::hex >> address >> name;
		names[name] = address;
		auto &range = ranges[kext];
		range.from = std::min(range.from, address);
		range.to = std::max(range.to, address);
	}
	ranges["com.apple.driver.AppleGraphicsDevicePolicy"] = {Base + 0x13e06000, Base + 0x13e12000};   // it has no names; Sequoia 15.8.5
	// The ways from Apple's drivers into the kernel.
	for (uint64_t stub = Base + 0x10000; stub < Base + 0x24000; stub += 6) {
		auto code = reinterpret_cast<uint8_t *>(stub);
		if (code[0] != 0xff || code[1] != 0x25) break;
		int32_t distance;
		memcpy(&distance, code + 2, 4);
		auto slot = reinterpret_cast<void (**)()>(stub + 6 + distance);
		if (reinterpret_cast<uint64_t>(*slot) >> 48 == 0xdead) *slot = unexpected;
		if (stub == Base + 0x100e4 || stub == Base + 0x100de) *slot = reinterpret_cast<void (*)()>(copy);
		if (stub == Base + 0x100b4) *slot = reinterpret_cast<void (*)()>(clear);
		if (stub == Base + 0x10114) *slot = nothing;
	}
}

// Each story runs in a process of its own, on fresh memory.
static void story(const char *title, std::function<void()> tell) {
	printf("\n%s\n", title);
	fflush(stdout);
	auto child = fork();
	if (!child) {
		faults = 0;
		tell();
		fflush(stdout);
		_exit(faults ? 1 : 0);
	}
	int result;
	waitpid(child, &result, 0);
	if (result) {
		printf("  BAD  this story did not end well (%s %d)\n", WIFSIGNALED(result) ? "signal" : "result", WIFSIGNALED(result) ? WTERMSIG(result) : WEXITSTATUS(result));
		faults++;
	}
}

static KernelPatcher patcher;
static IOService cards[3];
static void put(std::vector<uint32_t> numbers, uint32_t board = 0xc1) {
	DeviceInfo::cards.clear();
	for (size_t i = 0; i < numbers.size(); i++) {
		cards[i] = IOService();
		cards[i].number = numbers[i];
		cards[i].board = board;
		DeviceInfo::cards.push_back({&cards[i], numbers[i] == 0x2484 ? 0x10deu : 0x1002u});
	}
	look(nullptr, patcher);
}
static void loadOne(size_t i) {
	kexts[i].loadIndex = i;
	auto &range = ranges[kexts[i].id];
	if (!kexts[i].off) loaded(nullptr, patcher, i, range.from, range.to - range.from);
}
static void load() {
	for (size_t i = 0; i < Kexts; i++) {
		loadOne(i);
	}
}
static size_t differences(const std::vector<uint8_t> &before) {
	size_t count = 0;
	for (size_t i = 0; i < length; i++) count += before[i] != reinterpret_cast<uint8_t *>(Base)[i];
	return count;
}
// The board check, which is one letter in another driver.
static uint8_t *boardCheck() {
	auto &range = ranges["com.apple.driver.AppleGraphicsDevicePolicy"];
	static const char name[] = "ConfigMap\0Default\0board-i";
	auto at = memmem(reinterpret_cast<void *>(range.from), range.to - range.from, name, sizeof(name) - 1);
	if (!at) { printf("BAD  the board check is missing\n"); exit(2); }
	return static_cast<uint8_t *>(at) + sizeof(name) - 1;
}
static std::vector<uint8_t> memory() { auto at = reinterpret_cast<uint8_t *>(Base); return {at, at + length}; }

// Security processor: Apple's start sequence writes to the card. This one only writes down what it does.
struct Step { char kind; uint32_t place, value; bool operator==(const Step &o) const { return kind == o.kind && place == o.place && value == o.value; } };
static std::vector<Step> steps;
static uint8_t *shared;
static std::vector<std::vector<uint8_t>> given;
static uint32_t readCard(void *, uint32_t place, uint32_t, uint32_t) { steps.push_back({'r', place, 0}); return 0; }
static void writeCard(void *, uint32_t place, uint32_t, uint32_t value, uint32_t) {
	steps.push_back({'w', place, value});
	if (place == 0x63 || place == 0x64) return;
}
static uint32_t waitCard(void *, void *, void *, uint32_t) {
	// The card would now take what lies in the shared memory.
	std::vector<uint8_t> now(shared, shared + 0x30000);
	if (given.empty() || given.back() != now) given.push_back(now);
	return 0;
}
static std::vector<Step> startSecurity(uint32_t kind) {
	steps.clear();
	given.clear();
	static uint8_t context[0x9000], space[0x30000];
	memset(context, 0, sizeof(context));
	memset(space, 0, sizeof(space));
	shared = space;
	*reinterpret_cast<uint64_t *>(context + 0xb38) = 0x8000000;
	*reinterpret_cast<uint8_t **>(context + 0xb48) = space;
	*reinterpret_cast<uint32_t *>(context + 0x7d94) = kind;
	static uint64_t table[64];
	for (auto &entry : table) entry = reinterpret_cast<uint64_t>(nothing);
	*reinterpret_cast<void **>(context + 8) = table;
	*reinterpret_cast<void **>(context + 0x10) = table;
	// The three steps in Apple's order; the first one also loads `tos_spl_table`.
	for (auto step : {"_psp_bootloader_load_11_0", "_psp_bootloader_load_sysdrv_11_0", "_psp_bootloader_load_sos_11_0"})
		if (auto result = apple<uint32_t(void *)>(step)(context)) {
			steps.push_back({'=', 0, result});
			return steps;
		}
	steps.push_back({'=', 0, 0});
	return steps;
}
static void standInForCard() {
	jump(names["_psp_cgs_read_register"], reinterpret_cast<void *>(readCard));
	jump(names["_psp_cgs_write_register"], reinterpret_cast<void *>(writeCard));
	jump(names["_psp_cos_wait_for"], reinterpret_cast<void *>(waitCard));
	jump(names["_psp_assertion"], reinterpret_cast<void *>(nothing));
	jump(names["_psp_cos_log"], reinterpret_cast<void *>(nothing));
}

static uint32_t keepHandle(void *, void **input, void **output) { *output = input[0]; return 0; }
struct Listed { uint32_t kind; const uint8_t *data; uint32_t size, version; };
static std::vector<Listed> graphicsList(uint32_t revision, uint32_t &result) {
	static uint8_t context[0x2000], out[0x1000];
	memset(context, 0, sizeof(context));
	memset(out, 0, sizeof(out));
	static uint64_t table[64];
	table[6] = reinterpret_cast<uint64_t>(keepHandle);
	*reinterpret_cast<void **>(context + 0x10) = table;
	jump(names["_gc_cos_write_amdlog"], reinterpret_cast<void *>(nothing));
	struct Version { uint32_t major, minor, revision, zero; } version {10, 3, revision, 0};
	result = apple<uint32_t(void *, Version, void *)>("_gc_set_fw_entry_info")(context, version, out);
	std::vector<Listed> all;
	for (uint32_t i = 0; i < *reinterpret_cast<uint32_t *>(context + 0x340); i++) {
		auto at = out + 0x18 + i * 48;
		all.push_back({*reinterpret_cast<uint32_t *>(at + 4), *reinterpret_cast<uint8_t **>(at + 8), *reinterpret_cast<uint32_t *>(at + 0x10), 0});
	}
	return all;
}
static bool capabilities(uint32_t device, uint32_t revision, uint8_t board) {
	uint32_t question[16] {};
	question[4] = device; question[5] = revision == 0x29; question[6] = Family; question[7] = revision;
	reinterpret_cast<uint8_t *>(question)[0x23] = board;
	apple<bool(void *)>("__Z18findDeviceAsicCapsP18PowerPlayCallbacks")(question);
	return *reinterpret_cast<uint64_t *>(question + 10) == names[revision < 0x32 ? "__ZL23CAIL_DDI_CAPS_NAVI21_A0" : "__ZL23CAIL_DDI_CAPS_NAVI23_A0"];
}

static uint32_t says;
static uint32_t sent(void *, uint32_t) { return 0; }
static uint32_t answered(void *, uint32_t *to) { *to = says; return 0; }
static uint32_t powerCheck(uint32_t kind, uint32_t answer) {
	static uint8_t context[0x1000];
	*reinterpret_cast<uint32_t *>(context + 0x2c8) = kind;
	says = answer;
	jump(names["_smu_11_0_7_send_message"], reinterpret_cast<void *>(sent));
	jump(names["_smu_11_0_7_read_argument"], reinterpret_cast<void *>(answered));
	jump(names["_smu_log"], reinterpret_cast<void *>(nothing));
	return apple<uint32_t(void *)>("_smu_11_0_7_check_fw_version")(context);
}
static uint32_t chipOfGraphics() {
	static void *methods[512];
	for (auto &method : methods) method = reinterpret_cast<void *>(nothing);
	void *object = methods;
	return apple<uint32_t(void *)>("__ZN32AMDRadeonX6000_AMDNavi23Hardware23readChipRevFromRegisterEv")(&object);
}
static uint32_t chipOfDisplay() { return apple<uint32_t(void *)>("__ZNK32AMDRadeonX6000_AmdAsicInfoNavi2327getEnumeratedRevisionNumberEv")(nullptr); }

// What the 3D driver makes and starts.
static void *room(size_t size) { return calloc(1, size); }
static uint32_t engineAsked;
static uint32_t yes(void *) { return 1; }
static void *channel(void *, uint32_t engine, uint32_t, uint32_t) { engineAsked = engine; return nullptr; }
static uint8_t abilities[0x1000];
static void *getAbilities(void *) { return abilities; }
struct Engines { bool made, started; bool draws, copies, copiesTwice, video; std::set<uint32_t> copyWork; };
static Engines engines() {
	static void *methods[512];
	for (auto &method : methods) method = reinterpret_cast<void *>(yes);
	methods[0x158 / 8] = methods[0x178 / 8] = reinterpret_cast<void *>(getAbilities);
	auto object = static_cast<uint8_t *>(room(0x30000));
	*reinterpret_cast<void **>(object) = methods;
	*reinterpret_cast<void **>(object + 0x18) = object;
	*reinterpret_cast<void **>(object + 0x20) = object;
	for (auto name : {"__ZN33AMDRadeonX6000_AMDNavi23PM4EnginenwEm", "__ZN38AMDRadeonX6000_AMDSDMAEngine_GC_10_3_4nwEm", "__ZN30AMDRadeonX6000_AMDVCN3HWEnginenwEm"})
		jump(names[name], reinterpret_cast<void *>(room));
	for (auto name : {"__ZN33AMDRadeonX6000_AMDNavi23PM4EngineC1Ev", "__ZN38AMDRadeonX6000_AMDSDMAEngine_GC_10_3_4C1Ev", "__ZN30AMDRadeonX6000_AMDVCN3HWEngineC1Ev"})
		jump(names[name], reinterpret_cast<void *>(nothing));
	Engines result {};
	result.made = apple<bool(void *)>("__ZN32AMDRadeonX6000_AMDNavi23Hardware17allocateHWEnginesEv")(object);
	auto engine = [&](size_t at) { return *reinterpret_cast<void ***>(object + at); };
	result.draws = engine(0x3b0); result.copies = engine(0x3b8); result.copiesTwice = engine(0x3c0); result.video = engine(0x3f0);
	for (size_t at : {0x3b0, 0x3b8, 0x3c0}) if (engine(at)) *engine(at) = methods;
	result.started = apple<bool(void *)>("__ZN26AMDRadeonX6000_AMDHardware14startHWEnginesEv")(object);
	auto parent = reinterpret_cast<void **>(names["__ZTV26AMDRadeonX6000_AMDHardware"]);
	for (size_t i = 0; i < 0x360 / 8; i++) if (i == 0x328 / 8 || i == 0x338 / 8) parent[i] = reinterpret_cast<void *>(channel);
	for (uint32_t priority = 0; priority < 2; priority++)
		for (uint32_t index = 0; index < 6; index++) {
			engineAsked = 99;
			apple<void *(void *, uint32_t, uint32_t, uint32_t)>("__ZN28AMDRadeonX6000_AMDRTHardware12getHWChannelE18_eAMD_CHANNEL_TYPE11SS_PRIORITYj")(object, 2, priority, index);
			result.copyWork.insert(engineAsked);
		}
	return result;
}

// Power settings of the board: where does Apple's function put what the card's own firmware says?
static uint32_t readTable(void *, uint32_t number, uint8_t *to, uint32_t size) {
	if (number != 0x11 || size != 0x128) return 1;
	for (uint32_t i = 0; i < size; i++) to[i] = static_cast<uint8_t>(i * 7 + 1);
	return 0;
}
struct Power { size_t length, first, last; bool same; };
static Power powerTable() {
	static uint8_t context[0x1000], inner[0x100], table[0x2000];
	memset(table, 0, sizeof(table));
	*reinterpret_cast<void **>(context + 0x3d0) = inner;
	*reinterpret_cast<void **>(inner) = table;
	jump(names["_smu_cgs_read_data_table"], reinterpret_cast<void *>(readTable));
	jump(names["_smu_dpm_svc_initialize_dpm_context"], reinterpret_cast<void *>(sent));
	jump(names["_smu_assertion"], reinterpret_cast<void *>(nothing));
	apple<uint32_t(void *)>("_smu_11_0_7_core_initialize_smc_tables")(context);
	Power result {};
	result.length = *reinterpret_cast<uint64_t *>(inner + 0x78);
	if (apple<uint32_t(void *)>("_smu_11_0_7_append_vbios_pptable")(context)) return result;
	for (size_t i = 0; i < sizeof(table); i++) if (table[i]) { if (!result.first) result.first = i; result.last = i; }
	result.same = true;
	for (size_t i = 0; i < 0x124; i++) result.same &= table[result.first + i] == static_cast<uint8_t>((i + 4) * 7 + 1);
	return result;
}

// The display driver has no names inside. These are places in the macOS that the test runs on (Sequoia 15.8.5).
template <size_t N> static uint8_t *place(const int16_t (&pattern)[N]) {
	auto &range = ranges["com.apple.kext.AMDRadeonX6000Framebuffer"];
	Changes search(patcher, 0, 0);
	auto at = search.only(pattern, reinterpret_cast<uint8_t *>(range.from), range.to - range.from, "not there");
	if (!at) { printf("BAD  a place of the display driver is missing\n"); exit(2); }
	return at;
}
struct Identity { uint32_t chip, family, more, revision, rest[6]; };
struct Screens { uint32_t version[4]; const uint32_t *numbers; uint32_t pipes, mixers, sources, units, together; uint8_t *gates; };
static Screens screens() {
	static const int16_t version[] {0x83, 0xc0, 0xc4, 0x83, 0xf8, -1, 0xb8, 0x0f, 0x00, 0x00, 0x00, 0x0f, 0x43, 0xc1};
	static const int16_t pool[] {0x48, 0x8d, 0x0d, -1, -1, -1, -1, 0x49, 0x89, 0x8d, 0x68, 0x04, 0x00, 0x00, 0x48, 0x8d, 0x0d, -1, -1, -1, -1,
		0x49, 0x89, 0x8d, 0x60, 0x04, 0x00, 0x00, 0x48, 0xb9, -1, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0x49, 0x89, 0x8d, 0xa8, 0x02, 0x00, 0x00,
		0x41, 0xc7, 0x85, 0x78, 0x03, 0x00, 0x00, -1, 0x00, 0x00, 0x00, 0x48, 0xb9, 0x58};
	Screens result {};
	size_t i = 0;
	for (uint32_t revision : {0x28, 0x32, 0x3c, 0x46})
		result.version[i++] = reinterpret_cast<uint32_t (*)(Identity)>(place(version) - (0xc081166 - 0xc081084))(Identity {0, Family, 0, revision, {}});
	auto at = place(pool);
	auto number = [](uint8_t *from) { uint32_t value; memcpy(&value, from, 4); return value; };
	result.numbers = reinterpret_cast<uint32_t *>(goal(at + 3));
	result.pipes = number(at + 30);
	result.mixers = number(at + 52);
	result.sources = number(at + (0xc0e6d2b - 0xc0e6b1d) + 7);
	auto table = goal(at + (0xc0e6f05 - 0xc0e6b1d) + 10);
	result.units = number(table + 0x1c);
	result.together = number(table + 0x104);
	return result;
}
// Lets Apple's function choose the functions that switch parts of the display off, and says whether they are empty.
static bool emptyGates() {
	auto &range = ranges["com.apple.kext.AMDRadeonX6000Framebuffer"];
	static const uint8_t end[] {0x48, 0x89, 0x88, 0xf8, 0x00, 0x00, 0x00};
	(void)end; (void)range;
	auto construct = reinterpret_cast<uint8_t *>(Base + 0xc0b20d2);
	auto display = static_cast<uint8_t *>(room(0x10000)), sequence = static_cast<uint8_t *>(room(0x1000)), context = static_cast<uint8_t *>(room(0x1000));
	*reinterpret_cast<void **>(display + 0xe9e0) = sequence;
	*reinterpret_cast<void **>(display + 0x308) = context;
	reinterpret_cast<void (*)(void *)>(construct)(display);
	for (size_t at : {0xe0, 0xe8, 0xf0, 0xf8}) {
		auto function = *reinterpret_cast<uint8_t **>(sequence + at);
		if (!function || *function != 0xc3) return false;
		reinterpret_cast<void (*)(void *, void *, bool)>(function)(nullptr, nullptr, true);
	}
	return true;
}

static ChipRow *row(uint32_t device, uint32_t stepping, uint32_t board) { return apple<ChipRow *(uint64_t, uint64_t, uint64_t)>("_DevGetDeviceInfoEntry")(device, stepping, board); }
static bool supported(uint32_t device, uint32_t board) { return apple<bool(uint32_t, uint32_t)>("_DevIsSupportedDevice")(device, board); }
static const Chip &chipOf(const Card &card) {
	for (auto &chip : chips) if (chip.number == card.chip) return chip;
	exit(2);
}
static bool accepted(const Card &card, const Chip &chip, uint32_t board, uint32_t step) {
	auto found = row(card.device, step, board);
	return found && found->revision == chip.revision + step && found->family == Family && supported(card.device, board)
		&& capabilities(card.device, chip.revision + step, static_cast<uint8_t>(board));
}

// A card whose chip needs AMD's firmware: Navi 22 and 24.
static void newChip(const Card &card, const Chip &chip) {
	standInForCard();
	uint32_t result;
	auto listLike = graphicsList(4, result).size();
	auto like = startSecurity(14);
	auto likeGiven = given.size();
	put({card.device});
	check(cards[0].registered && cards[0].properties["HackbookRadeon"] == "yes", "the card is offered to Apple's drivers");
	load();
	for (size_t i = 0; i < Kexts; i++) check(!strcmp(state.kexts[i], i == Graphics && !chip.small ? "not needed" : "ready"), kexts[i].id);
	bool all = true;
	for (uint32_t board : {0x00, 0xc0, 0xc1, 0xc3, 0xc7, 0xcf, 0xd7, 0xff}) all &= accepted(card, chip, board, 0);
	check(all, "Apple's library accepts the card in all its versions");
	auto found = row(card.device, 0, 0xc1);
	if (!found) return;
	auto lists = static_cast<const StartValues *const *>(found->startValues);
	check(lists[1]->block == 0xb && lists[1]->values == chip.startValues, "it gets the start values of its own chip");
	check(row(0x73ff, 0, 0xc1), "the lists are whole: the RX 6600 is still in it");
	auto list = graphicsList(chip.graphics & 0xff, result);
	check(!result && list.size() == listLike - (chip.small ? 2 : 1), "Apple's library lists the graphics firmware, without the parts that AMD does not have");
	size_t right = 0;
	for (auto &entry : list)
		for (size_t i = 0; i < chip.partCount; i++) right += entry.data == chip.parts[i].data && entry.size == chip.parts[i].size;
	check(right == list.size(), "every one of them is AMD's part for this chip, with its size");
	auto way = startSecurity(chip.small ? 15 : 13);
	check(way == like && given.size() == likeGiven, "the security processor is started in the same steps as an RX 6600");
	size_t parts = 0;
	for (size_t i = 0; i < SecurityParts; i++)
		for (auto &once : given) if (!memcmp(once.data(), chip.security[i].data, chip.security[i].size)) { parts++; break; }
	check(parts == SecurityParts, "and gets AMD's four parts for this chip");
	check(powerCheck(chip.small ? 0xa : 8, chip.small ? 0xd : 0xf) == 0, "the number of its power firmware does not stop it");
	struct { uint32_t version, size; const uint8_t *data; } power {};
	apple<uint32_t(void *, void *)>("_smu_11_0_7_get_ucode_consts")(nullptr, &power);
	check(power.data == (chip.small ? firmware24_smc : firmware22_smc) && power.version >> 16 == (chip.small ? 73 : 65), "power control gets AMD's firmware for this chip");
	check(chipOfGraphics() == 0x3c, "Apple's Metal hears a number that it knows");
	check(chipOfDisplay() == chip.revision, "the display driver hears the real one");
	auto table = powerTable();
	check(table.length == (chip.small ? 0x760 : 0x684), "the table of power settings has the length of this chip");
	check(table.first == 0x322 + (chip.small ? 0x61c : 0x540) && table.last == table.first + (chip.small ? 0x123 : 0xf7), "the board's own power settings come to the right place in it");
	if (chip.small) check(table.same, "and are the same bytes as on the card");
	auto made = engines();
	check(made.made && made.started && made.draws && made.copies, "the 3D driver makes and starts its engines");
	check(made.copiesTwice == !chip.small && made.video == !chip.small, chip.small ? "one copy engine and no video, as the chip has it" : "two copy engines and video, as the chip has it");
	check(made.copyWork == (chip.small ? std::set<uint32_t> {1} : std::set<uint32_t> {1, 2}), "work for copying only goes to engines that exist");
	auto seen = screens();
	check(seen.version[0] == 14 && seen.version[1] == 14 && seen.version[2] == 15, "the display code still sorts the other chips as before");
	uint32_t count = chip.small ? 2 : 5;
	bool counts = seen.pipes == count && seen.mixers == count && seen.sources == count && seen.units == count;
	for (size_t i = 0; i < 5; i++) counts &= seen.numbers[i] == count;
	counts &= seen.numbers[7] == count && seen.numbers[9] == count && seen.numbers[8] == 16;
	check(counts, chip.small ? "the display has two of everything" : "the display of the other chips is not touched");
	if (chip.small) {
		check(seen.version[3] == 15, "the display code takes it for the kind of Navi 23");
		check(seen.together == 0x100, "it never joins four pipes for one screen");
		auto blocks = static_cast<const Block *>(found->blocks);
		auto original = reinterpret_cast<const Block *>(names["_swipInfoNavi23"]);
		size_t mine = 0, theirs = 0;
		bool video = false, one = false;
		for (; blocks[mine].number; mine++) {
			video |= blocks[mine].number == VideoBlock || blocks[mine].number == PictureBlock;
			one |= blocks[mine].number == CopyBlock && blocks[mine].count == 1;
		}
		while (original[theirs].number) theirs++;
		check(!video && one && mine + 2 == theirs, "the list of its blocks has one copy engine and no video");
	}
	check(emptyGates() == chip.small, chip.small ? "nothing tries to switch parts of the display off" : "parts of the display can still be switched off");
}

// A card of a chip that Apple's drivers know: Navi 21 and 23.
static void knownChip(const Card &card, const Chip &chip, uint32_t board) {
	auto before = memory();
	auto check1 = boardCheck();
	put({card.device}, board);
	check(cards[0].registered == !card.apple && cards[0].properties.count("HackbookRadeon") == !card.apple, card.apple ? "macOS offers it itself, and we do not do it twice" : "the card is offered to Apple's drivers");
	load();
	check(!strcmp(state.kexts[Graphics], "not needed") && !strcmp(state.kexts[Display], "not needed"), "the 3D and the display driver stay as they are");
	check(!strcmp(state.kexts[Library], "ready") || !strcmp(state.kexts[Library], "nothing to do"), state.kexts[Library]);
	check(!strcmp(state.kexts[Policy], "ready") && *check1 == 'x', "the board check is off");
	auto again = memory();
	size_t steps = chip.number == 21 ? 2 : 1;
	bool good = true;
	for (uint32_t step = 0; step < steps; step++) good &= accepted(card, chip, board, step);
	// Two versions are missing in Apple's second list, and run all the same as Apple's own cards.
	if (!(card.apple && !strcmp(state.kexts[Library], "nothing to do"))) check(good, "Apple's library accepts the card");
	else check(row(card.device, 0, board) && differences(before) == 1, "Apple's library knows it, and only the board check is changed");
	uint32_t result;
	check(graphicsList(chip.number == 21 ? 0 : 4, result).size() > 10 && !result, "it gets Apple's own graphics firmware");
	(void)again;
}

int main(int, char **words) {
	open(words[1]);
	// Where Apple's functions look for the kernel's sign against overwritten memory.
	static uint64_t sign = 0x1234567890;
	*reinterpret_cast<uint64_t **>(goal(apple<uint8_t>("_smu_11_0_7_append_vbios_pptable") + 0x14)) = &sign;

	story("macOS without the driver: does the test see what is known to be true?", [&] {
		check(!row(0x73df, 0, 0xc1) && !supported(0x73df, 0xc1) && !row(0x743f, 0, 0xc1), "Apple's library does not know the RX 6700 and RX 6500 XT");
		check(row(0x73ff, 0, 0xc1) && supported(0x73ff, 0xc1), "it knows the RX 6600");
		check(!row(0x73ff, 0, 0xcf) && !row(0x73ff, 0, 0xdf), "it does not know the RX 6600 LE and RX 6750 GRE 10GB");
		check(!capabilities(0x73df, 0x32, 0xc1) && capabilities(0x73ff, 0x3c, 0xc1), "the same for its list of capabilities");
		uint32_t result;
		check(graphicsList(2, result).empty() && result && graphicsList(5, result).empty() && result, "it has no graphics firmware for them");
		check(graphicsList(4, result).size() > 10 && !result, "it has it for the RX 6600");
		standInForCard();
		check(startSecurity(13).back().value != 0 && startSecurity(15).back().value != 0, "it can't start their security processors");
		check(startSecurity(14).back().value == 0, "it can start the one of the RX 6600");
		check(powerCheck(8, 0xf) != 0 && powerCheck(0xa, 0xd) != 0, "it would stop them at the number of their power firmware");
		auto table = powerTable();
		check(table.length == 0x684 && table.first == 0x862, "its power table is the one of the larger chips");
		auto made = engines();
		check(made.made && made.started && made.copiesTwice && made.video && made.copyWork.size() == 2, "its 3D driver makes two copy engines and video");
		auto seen = screens();
		check(seen.version[2] == 15 && seen.version[3] == 12 && seen.numbers[0] == 5, "its display code takes the RX 6500 XT for something else");
		check(!emptyGates(), "it switches parts of the display off");
		check(*boardCheck() == 'd', "the board check is on");
	});

	for (auto &card : series) {
		auto &chip = chipOf(card);
		for (uint32_t board : chip.parts ? std::vector<uint32_t> {0xc1} : std::vector<uint32_t> {0x00, 0xc0, 0xc1, 0xc7, 0xcb, 0xcf, 0xdf}) {
			if (card.device == 0x73ff && board == 0xdf) continue;   // tested below as Navi 22
			char title[120];
			snprintf(title, sizeof(title), "A PC with the card %04x, version %02x: %s", card.device, board, chip.name);
			story(title, [&] { chip.parts ? newChip(card, chip) : knownChip(card, chip, board); });
		}
	}
	story("A PC with the card 73ff, version df: RX 6750 GRE 10GB (Navi 22)", [&] {
		standInForCard();
		uint32_t result;
		auto listLike = graphicsList(4, result).size();
		auto like = startSecurity(14);
		auto likeGiven = given.size();
		put({0x73ff}, 0xdf);
		check(cards[0].registered && cards[0].properties["HackbookRadeon"] == "yes", "the card is offered to Apple's drivers");
		load();
		for (size_t i = 0; i < Kexts; i++) check(!strcmp(state.kexts[i], i == Graphics ? "not needed" : "ready"), kexts[i].id);
		auto &chip = chipOf(navi22Gre);
		check(accepted(navi22Gre, chip, 0xdf, 0), "Apple's library accepts 73ff rev df as Navi 22");
		check(row(0x73ff, 0, 0xc1) && capabilities(0x73ff, 0x3c, 0xc1), "RX 6600 (73ff rev c1) stays Navi 23");
		auto found = row(0x73ff, 0, 0xdf);
		check(found && found->board == 0xdf && found->revision == 0x32, "its row is pinned to rev df and Navi 22");
		if (!found) return;
		auto lists = static_cast<const StartValues *const *>(found->startValues);
		check(lists[1]->block == 0xb && lists[1]->values == chip.startValues, "it gets Navi 22 start values");
		auto list = graphicsList(chip.graphics & 0xff, result);
		check(!result && list.size() == listLike - 1, "it gets Navi 22 graphics firmware");
		auto way = startSecurity(13);
		check(way == like && given.size() == likeGiven, "security processor steps match RX 6600");
		check(chipOfDisplay() == 0x32, "the display driver hears Navi 22 (0x32)");
	});

	auto before = memory();
	for (auto &[title, numbers, navi] : std::vector<std::tuple<const char *, std::vector<uint32_t>, bool>> {
		{"A PC without a card", {}, false}, {"A PC with an RX 580", {0x67df}, false}, {"A PC with a card from Nvidia", {0x2484}, false},
		{"A PC with an RX 7600", {0x7480}, false}, {"A PC with an RX 5700", {0x731f}, true}, {"An RX 6700 together with an RX 6600", {0x73df, 0x73ff}, true},
		{"An RX 6800 together with an RX 6700", {0x73bf, 0x73df}, true}, {"An RX 6400 together with an RX 6700", {0x743f, 0x73df}, true}})
		story(title, [&] {
			auto letter = boardCheck();
			put(numbers);
			load();
			check(differences(before) == navi && (*letter == 'x') == navi, navi ? "only the board check is changed" : "nothing is changed");
			bool offered = false;
			for (auto &card : cards) offered |= card.registered || !card.properties.empty();
			check(!offered, "nothing is offered to macOS");
		});
	for (uint32_t number : {0x73df, 0x743f, 0x73ef, 0x73a5})
		story("The trial in a macOS without the card", [&] {
			trialArgument = number;
			put({});
			load();
			check(differences(before) > 0 && !strcmp(state.kexts[Library], "ready"), "the changes are made");
		});
	story("A MacPro7,1 keeps its native AGDP board check", [&] {
		auto letter = boardCheck();
		auto *orgBoard = BaseDeviceInfo::get().boardIdentifier;
		BaseDeviceInfo::get().boardIdentifier = "Mac-27AD2F918AE68F61";
		put({0x73bf}, 0xc1);
		load();
		BaseDeviceInfo::get().boardIdentifier = orgBoard;
		check(*letter == 'd' && !strcmp(state.kexts[Policy], "nothing to do"), "board-id is left untouched on MacPro7,1");
	});
	story("A trial while a real card is there", [&] {
		trialArgument = 0x743f;
		put({0x73df});
		check(state.device == 0x73df, "the real card counts");
	});
	story("A trial with a number that is no such card", [&] {
		trialArgument = 0x1234;
		put({});
		load();
		check(differences(before) == 0, "nothing is changed");
	});
	story("Two of the same card", [&] {
		put({0x73df, 0x73df});
		check(cards[0].registered, "the first one is offered");
	});
	story("WhateverGreen was at the board check first", [&] {
		*boardCheck() = 'x';
		put({0x73df});
		loadOne(Policy);
		check(!strcmp(state.kexts[Policy], "nothing to do") && *boardCheck() == 'x', "it stays as it is");
	});

	// Another macOS: one place at a time is not as expected.
	for (uint32_t number : {0x73df, 0x743f}) {
		const char *model = number == 0x73df ? "RX 6700" : "RX 6400";
		auto kept = [&](size_t which, const std::vector<uint8_t> &was) {
			put({number});
			loadOne(which);
			check(differences(was) == 0 && strcmp(state.kexts[which], "ready"), "nothing is changed");
		};
		std::vector<const char *> hidden {"_DeviceCapabilityTbl", "__ZL20CAIL_ASIC_CAPS_TABLE", "_swipInfoNavi23", "__ZL23CAIL_DDI_CAPS_NAVI23_A0", "_navi23GoldenRegisterSettings",
			"__ZL15deviceTypeTable", "_gc_10_3_4_me_ucode", "_gc_10_3_4_se0_tap_delays", "_gc_set_fw_entry_info", "_gc_10_3_4_get_fw_constants", "_smu_11_0_7_ucode",
			"_smu_11_0_7_check_fw_version", "_psp_get_external_fw"};
		if (number == 0x743f) hidden.insert(hidden.end(), {"_smu_11_0_7_core_initialize_smc_tables", "_smu_11_0_7_append_vbios_pptable"});
		for (auto name : hidden)
			story((std::string(model) + ", a macOS without " + name).c_str(), [&] { patcher.hidden = name; kept(Library, before); });
		std::map<std::string, size_t> different {{"_gc_set_fw_entry_info", 0x200}, {"_smu_11_0_7_check_fw_version", 0xa0},
			{"_gc_10_3_4_get_fw_constants", 0x340}, {"_DeviceCapabilityTbl", 21600}, {"__ZL20CAIL_ASIC_CAPS_TABLE", 507 * 40}, {"__ZL15deviceTypeTable", 84 * 8},
			{"_gc_10_3_4_me_ucode", 56}, {"_smu_11_0_7_ucode", 16}};
		if (number == 0x743f) different.insert({{"_smu_11_0_7_core_initialize_smc_tables", 0x40}, {"_smu_11_0_7_append_vbios_pptable", 0x490}, {"_swipInfoNavi23", 200}});
		for (auto &[name, size] : different)
			story((std::string(model) + ", a macOS where this is different: " + name).c_str(), [&, name = name, size = size] {
				memset(apple<uint8_t>(name.c_str()), 0x90, size);
				kept(Library, memory());
			});
		if (number != 0x743f) continue;
		for (auto name : {"__ZN32AMDRadeonX6000_AMDNavi23Hardware17allocateHWEnginesEv", "__ZN26AMDRadeonX6000_AMDHardware14startHWEnginesEv", "__ZN28AMDRadeonX6000_AMDRTHardware12getHWChannelE18_eAMD_CHANNEL_TYPE11SS_PRIORITYj"}) {
			story((std::string(model) + ", a macOS without " + name).c_str(), [&] { patcher.hidden = name; kept(Graphics, before); });
			story((std::string(model) + ", a macOS where this is different: " + name).c_str(), [&] { memset(apple<uint8_t>(name), 0x90, 0x98); kept(Graphics, memory()); });
		}
		// Every place that the display driver gets changed at, one after the other.
		std::vector<size_t> places;
		story("The places in the display driver", [&] {
			put({number});
			loadOne(Display);
			check(!strcmp(state.kexts[Display], "ready"), "all are found");
		});
		for (uint64_t at : {0xc081166, 0xc0e6db4, 0xc056794, 0xc152fe4, 0xc0e6b1d, 0xc216c98, 0xc0e6d2b, 0xc0e6f05, 0xc28984c, 0xc289934, 0xc0b20e7}) {
			char title[100];
			snprintf(title, sizeof(title), "%s, a macOS where the display driver is different at %lx", model, at);
			story(title, [&] {
				*reinterpret_cast<uint8_t *>(Base + at) ^= 0x40;
				kept(Display, memory());
			});
		}
	}
	story("A macOS where the board check is different", [&] {
		*boardCheck() = 'q';
		auto changed = memory();
		put({0x73df});
		loadOne(Policy);
		check(differences(changed) == 0 && strcmp(state.kexts[Policy], "ready"), "nothing is changed");
	});
	printf("\n%s\n", faults ? "THERE ARE FAULTS" : "All good.");
	return faults != 0;
}
