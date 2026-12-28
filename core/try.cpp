// Lets `core` start the made-up card. bench runs it: bench drive <log> target/core/try <folder with AMD's firmware>
#include "start.hpp"
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <fstream>
#include <iterator>
#include <string>
#include <sys/mman.h>
#include <unistd.h>
#include <vector>
using namespace radeon;

static constexpr uint64_t PcPlace = 0x123400000;   // as in bench/src/drive.rs

// What goes wrong, by order of the test.
static struct { uint32_t talks, writes, goneAfter, stuck; } trouble {0, 0, ~0u, ~0u};

static uint64_t talk(uint32_t what, uint32_t which, uint64_t value) {
	if (trouble.talks++ >= trouble.goneAfter) return 0xffffffff;
	if (what && which > 1 && which != 6 && which != 0x14 && which != 0x168e4) trouble.writes++;   // those only choose a place to read
	uint32_t question[4] {what, which, static_cast<uint32_t>(value), static_cast<uint32_t>(value >> 32)};
	uint64_t answer = 0;
	if (write(0, question, 16) != 16 || read(0, &answer, 8) != 8) exit(3);
	return !what && which == trouble.stuck ? 0 : answer;
}

static void *open(const char *variable, size_t size) {
	auto file = ::open(getenv(variable) ?: "", O_RDWR);
	auto memory = mmap(nullptr, size, PROT_READ | PROT_WRITE, MAP_SHARED, file, 0);
	if (file < 0 || memory == MAP_FAILED) { perror(variable); exit(3); }
	return memory;
}

int main(int, char **words) {
	setbuf(stdout, nullptr);
	auto folder = std::string(words[1]) + "/";
	std::vector<std::vector<uint8_t>> files;
	for (int i = 0; i < Files; i++) {
		std::ifstream file(folder + name(static_cast<FileName>(i)), std::ios::binary);
		files.push_back({std::istreambuf_iterator<char>(file), {}});
	}
	static Host host {};
	host.bus = {nullptr, [](void *, uint32_t reg) { return static_cast<uint32_t>(talk(0, reg, 0)); }, [](void *, uint32_t reg, uint32_t value) { talk(1, reg, value); },
		[](void *, uint32_t microseconds) { usleep(microseconds); }};
	host.bell = [](void *, uint32_t bell, uint64_t value) { talk(2, bell, value); };
	host.windowSize = 256 << 20;
	host.window = static_cast<uint8_t *>(open("CARD_MEMORY", host.windowSize));
	host.pc = static_cast<uint8_t *>(open("PC_MEMORY", Host::Pages * 4096));
	for (size_t i = 0; i < Host::Pages; i++) host.pages[i] = PcPlace + i * 4096;
	for (int i = 0; i < Files; i++) host.files[i] = {files[i].data(), files[i].size()};
	host.speed = 4, host.lanes = 4;   // as in the virtual PC in which AMD's driver was recorded
	host.say = [](void *, const char *what, uint32_t number) { printf("  %s: %x\n", what, number); };

	static Chip chip;
	auto answer = chip.read(host.bus);
	if (answer != Answer::Ok) return printf("%s\n", text(answer)), 1;

	// try <folder> [what goes wrong] [number]: is the answer the right one, and does it stay calm?
	auto what = std::string(words[2] ? words[2] : "nothing");
	auto number = words[2] && words[3] ? static_cast<uint32_t>(strtoul(words[3], nullptr, 0)) : 0;
	auto want = Answer::Ok;
	bool untouched = false;
	static std::vector<uint8_t> bad;
	if (what == "missing") host.files[number] = {nullptr, 0}, want = Answer::BadFirmware, untouched = true;
	else if (what == "short") host.files[number].size -= 4, want = Answer::BadFirmware, untouched = true;
	else if (what == "damaged") {   // places and sizes in its head that lead out of the file
		bad = files[number];
		for (size_t i = 32; i < 256; i++) bad[i] |= 0xf0;
		host.files[number].data = bad.data(), want = Answer::BadFirmware, untouched = true;
	} else if (what == "window") host.windowSize = 128 << 20, want = Answer::NoWindow, untouched = true;
	else if (what == "bios") trouble.stuck = 0x168e5, want = Answer::NoBoard, untouched = true;
	else if (what == "stuck") trouble.stuck = number, want = Answer::TooLate;
	else if (what == "gone") trouble.goneAfter = trouble.talks + number, want = Answer::NoCard;
	else if (what == "running") want = Answer::StillRunning, untouched = true;
	bool quiet = what != "nothing";
	if (quiet) host.say = nullptr;

	if (what == "running") {
		Start first(chip, host);
		if (first.run() != Answer::Ok) return printf("BAD the first start: %s\n", first.step), 1;
		first.stop();
	}
	trouble.writes = 0;
	Start start(chip, host);
	answer = start.run();
	if (what == "gone" && trouble.talks <= trouble.goneAfter) want = Answer::Ok;   // it stayed until the end
	if (what == "count") return fprintf(stderr, "%u\n", trouble.talks), 0;
	if (!quiet) printf("security %x, power %x, switched on %llx\n", start.securityVersion, start.powerVersion, static_cast<unsigned long long>(start.features));
	start.stop();
	start.stop();   // twice must not matter
	bool right = answer == want && !(untouched && trouble.writes);
	printf("%s %s %x: %s, at %s%s\n", right ? "good" : "BAD", what.c_str(), number, text(answer), start.step, untouched ? trouble.writes ? ", BUT IT WAS CHANGED" : ", nothing was changed" : "");
	return right ? 0 : 1;
}
