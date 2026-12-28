// Lets `core` start the made-up card. bench runs it: bench drive <log> target/core/try <folder with AMD's firmware>
#include "start.hpp"
#include "beside.hpp"

int main(int, char **words) {
	connect(words[1]);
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
	auto answer = start.run();
	if (what == "gone" && trouble.talks <= trouble.goneAfter) want = Answer::Ok;   // it stayed until the end
	if (what == "count") return fprintf(stderr, "%u\n", trouble.talks), 0;
	if (!quiet) printf("security %x, power %x, switched on %llx\n", start.securityVersion, start.powerVersion, static_cast<unsigned long long>(start.features));
	start.stop();
	start.stop();   // twice must not matter
	bool right = answer == want && !(untouched && trouble.writes);
	printf("%s %s %x: %s, at %s%s\n", right ? "good" : "BAD", what.c_str(), number, text(answer), start.step, untouched ? trouble.writes ? ", BUT IT WAS CHANGED" : ", nothing was changed" : "");
	return right ? 0 : 1;
}
