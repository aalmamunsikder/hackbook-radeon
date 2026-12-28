// Lets `core` make pictures on the made-up card, and asks the made-up screens what they show.
// bench runs it: SCREENS=... bench drive <log> target/core/show <folder with AMD's firmware> <what to try> [number]
#include "picture.hpp"
#include "start.hpp"
#include "beside.hpp"

static int bad = 0;
#define CHECK(what) do { if (!(what)) printf("BAD at line %d: %s (%s)\n", __LINE__, #what, picture.step), bad++; } while (0)

static constexpr uint64_t MB = 1 << 20;
static uint64_t place(uint32_t which) { return (40 + 38 * which) * MB; }

// Paints a picture into the card's memory, each one another, and returns what a screen that shows it answers.
static uint64_t paint(uint64_t from, uint32_t wide, uint32_t high, uint32_t row, uint32_t kind) {
	auto to = reinterpret_cast<volatile uint32_t *>(host.window + from);
	uint32_t sum = 0x811c9dc5;
	for (uint32_t y = 0; y < high; y++)
		for (uint32_t x = 0; x < row; x++) {
			uint32_t point = x < wide ? (x * 255 / wide) << 16 | (y * 255 / high) << 8 | ((x / 32 + y / 32 + kind) % 2 * 160 + kind * 13 % 64) : 0xff00ff;
			to[y * row + x] = point;
			if (x < wide)
				for (int shift = 16; shift >= 0; shift -= 8) sum = (sum ^ (point >> shift & 0xff)) * 0x01000193;
		}
	return wide | static_cast<uint64_t>(high) << 16 | static_cast<uint64_t>(sum) << 32;
}
static uint64_t seen(uint32_t which) { return talk(3, which, 0); }
static void plug(uint32_t which, uint32_t how) { talk(4, which, how); }

static Answer show(Picture &picture, uint32_t screen, uint32_t which, const Size &size, uint64_t &want, uint32_t kind) {
	uint32_t row = (size.wide[0] + 63u) & ~63u;
	want = paint(place(screen), size.wide[0], size.high[0], row, kind);
	return picture.show(screen, which, size, place(screen), row);
}
static bool about(Picture &picture, uint32_t which, Screen &screen) {
	uint8_t bytes[256];
	auto length = picture.ask(which, bytes);
	return screen.read(bytes, length, picture.fastest(which));
}

int main(int, char **words) {
	connect(words[1]);
	auto what = std::string(words[2]);
	auto number = words[3] ? static_cast<uint32_t>(strtoul(words[3], nullptr, 0)) : 0;
	auto say = host.say;
	if (what != "both") host.say = nullptr;
	Picture picture(chip, host);
	Screen screen;
	uint64_t want = 0, other = 0;

	if (what == "take") {
		auto old = paint(0, 2560, 1440, 2560, 0), mine = paint(place(0), 2560, 1440, 2560, 1);
		trouble.writes = 0;
		CHECK(picture.look() == Answer::Ok);
		CHECK(!trouble.writes);
		auto &one = picture.shown[1];
		CHECK(picture.sockets == 4 && picture.socket[0].plug == Plug::Port && picture.socket[1].plug == Plug::Hdmi && picture.socket[3].sender == 3 && picture.socket[2].line == 2);
		CHECK(!picture.shown[0].on && one.on && one.plain && one.socket == static_cast<int>(number) && one.row == 2560 && !one.from);
		CHECK(one.size.wide[0] == 2560 && one.size.wide[1] == 48 && one.size.wide[2] == 32 && one.size.wide[3] == 80 && one.size.high[0] == 1440 && one.size.high[2] == 5 && one.size.up[0] && !one.size.up[1]);
		CHECK(number == 1 || (one.size.khz > 241400 && one.size.khz < 241600));
		CHECK(seen(number) == old);
		CHECK(about(picture, number, screen) && screen.sizes[0].wide[0] == 2560);   // asking doesn't disturb it
		CHECK(picture.turn(0, 0) == Answer::NoScreen);
		CHECK(picture.turn(1, place(0) + 5) == Answer::BadSize);
		CHECK(picture.turn(1, 8192 * MB - 4096) == Answer::BadSize);
		CHECK(seen(number) == old);
		CHECK(picture.turn(1, place(0)) == Answer::Ok);
		CHECK(seen(number) == mine);
		picture.end();
		CHECK(seen(number) == old);
		if (number == 0) {   // the start of the card itself does not disturb the picture
			Start start(chip, host);
			CHECK(start.run() == Answer::Ok);
			CHECK(seen(0) == old);
			CHECK(picture.look() == Answer::Ok && picture.begin() == Answer::Ok);
			CHECK(seen(0) == 0);
			CHECK(about(picture, 0, screen) && show(picture, 0, 0, screen.sizes[0], want, 4) == Answer::Ok);
			CHECK(seen(0) == want);
		}
		return bad != 0;
	}
	if (what == "elsewhere") {   // the picture part and the card don't agree about the memory
		talk(1, 0x3935, 0x8100);
		CHECK(picture.look() == Answer::NoMemory);
		return bad != 0;
	}

	Start start(chip, host);
	if (start.run() != Answer::Ok) return printf("BAD, the card did not start: %s\n", start.step), 1;
	host.say = say;
	CHECK(picture.look() == Answer::Ok);
	if (what == "both") {
		CHECK(picture.begin() == Answer::Ok);
		for (uint32_t i = 0; i < picture.sockets; i++) {
			if (!picture.plugged(i)) { printf("%u: nothing\n", i + 1); continue; }
			CHECK(about(picture, i, screen));
			printf("%u: %s, %u x %u cm\n", i + 1, screen.name, screen.width, screen.height);
			for (size_t s = 0; s < screen.count; s++) printf("   %u x %u at %u.%02u Hz, %u kHz\n", screen.sizes[s].wide[0], screen.sizes[s].high[0], screen.sizes[s].hertz() / 100, screen.sizes[s].hertz() % 100, screen.sizes[s].khz);
			CHECK(show(picture, i, i, screen.sizes[0], want, i) == Answer::Ok);
			CHECK(seen(i) == want);
			if (i) CHECK(seen(0) == other); else other = want;   // the first one still stands
		}
		usleep(2600000);   // so that bench keeps what they show
		talk(0, 0, 0);
		// another picture on the first screen, and then the first screen goes: the second must not care
		auto second = seen(1);
		auto wide = picture.shown[0].size.wide[0], high = picture.shown[0].size.high[0];
		auto next = paint(place(3), wide, high, picture.shown[0].row, 7);
		CHECK(picture.turn(0, place(3)) == Answer::Ok);
		CHECK(seen(0) == next && seen(1) == second);
		picture.dark(0);
		CHECK(!seen(0) && seen(1) == second);
		picture.end();
		CHECK(!seen(1));
		start.stop();
	} else if (what == "sizes") {
		CHECK(picture.begin() == Answer::Ok);
		CHECK(about(picture, number, screen) && screen.count > 4);
		for (size_t s = 0; s < screen.count; s++) {
			auto answer = show(picture, 2, number, screen.sizes[s], want, static_cast<uint32_t>(s));
			CHECK(answer == Answer::Ok);
			CHECK(seen(number) == want);
		}
		auto wrong = screen.sizes[0];
		wrong.khz = 900000;
		CHECK(picture.show(2, number, wrong, place(2), 4096) == Answer::BadSize);
		wrong = screen.sizes[0];
		CHECK(picture.show(2, number, wrong, 8192 * MB - 4096, 4096) == Answer::BadSize && picture.show(2, number, wrong, place(2), 100) == Answer::BadSize);
		CHECK(seen(number) == want);      // a wrong wish changes nothing
		// onto another place in the list, and once more from the beginning
		CHECK(show(picture, 0, number, screen.sizes[0], want, 3) == Answer::Ok && seen(number) == want);
		CHECK(!picture.shown[2].on);
		picture.end();
		CHECK(!seen(number) && picture.begin() == Answer::Ok && show(picture, 1, number, screen.sizes[0], want, 5) == Answer::Ok && seen(number) == want);
	} else if (what == "flaw") {    // a screen with something wrong, then nothing, then a good one
		CHECK(picture.begin() == Answer::Ok);
		CHECK(about(picture, 0, screen) && show(picture, 1, 1, Size {148500, {1920, 88, 44, 148}, {1080, 4, 5, 36}, {true, true}}, other, 1) == Answer::Ok);
		plug(0, number);
		Screen broken;
		bool understood = about(picture, 0, broken);
		CHECK(understood == (number == 3 || number == 4));
		auto answer = show(picture, 0, 0, screen.sizes[0], want, 2);
		CHECK(answer == (number == 2 ? Answer::Ok : number == 5 ? Answer::NoScreen : Answer::Refused));
		CHECK(seen(0) == (number == 2 ? want : 0) && picture.shown[0].on == (number == 2));
		plug(0, 0);
		CHECK(!picture.plugged(0) && picture.show(0, 0, screen.sizes[0], place(0), 2560) == Answer::NoScreen);
		plug(0, 1);
		CHECK(picture.plugged(0) && show(picture, 0, 0, screen.sizes[0], want, 3) == Answer::Ok && seen(0) == want);
		CHECK(seen(1) == other);
	} else if (what == "stuck") {   // an answer that never comes
		trouble.stuck = number;
		auto answer = picture.begin();
		if (answer == Answer::Ok && about(picture, 0, screen)) answer = show(picture, 0, 0, screen.sizes[0], want, 1);
		else if (answer == Answer::Ok) answer = Answer::NoScreen;
		CHECK(answer == Answer::TooLate || answer == Answer::NoScreen || answer == Answer::NoBoard || answer == Answer::Refused);
		trouble.stuck = ~0u;
		picture.end();
		CHECK(!seen(0));
	} else if (what == "gone") {
		trouble.goneAfter = trouble.talks + (number < 100 ? number * 830 : 81500 + (number - 100) * 20);   // most of the first part is reading the BIOS
		auto answer = picture.begin();
		if (answer == Answer::Ok && about(picture, 0, screen)) answer = show(picture, 0, 0, screen.sizes[0], want, 1);
		CHECK(trouble.talks <= trouble.goneAfter || answer != Answer::Ok || !screen.count);
		picture.end();
	} else return printf("BAD, unknown: %s\n", what.c_str()), 1;
	printf("%s %s %u (%u talks)\n", bad ? "BAD" : "good", what.c_str(), number, trouble.talks);
	return bad != 0;
}
