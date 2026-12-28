// What a program needs to use the made-up card that bench runs beside it: its registers, its memory, AMD's firmware.
#pragma once
#include "hands.hpp"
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
	if ((what == 1 || what == 2) && which > 1 && which != 6 && which != 0x14 && which != 0x168e4) trouble.writes++;   // those only choose a place to read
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

static std::vector<std::vector<uint8_t>> files;
static Host host {};
static Chip chip;

static void connect(const char *where) {
	setbuf(stdout, nullptr);
	auto folder = std::string(where) + "/";
	for (int i = 0; i < Files; i++) {
		std::ifstream file(folder + name(static_cast<FileName>(i)), std::ios::binary);
		files.push_back({std::istreambuf_iterator<char>(file), {}});
	}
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

	auto answer = chip.read(host.bus);
	if (answer != Answer::Ok) { printf("%s\n", text(answer)); exit(1); }
}
