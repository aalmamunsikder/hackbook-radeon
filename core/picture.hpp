// Pictures of a Radeon RX 7600: takes over the one that the PC's start left on the screen, sets other sizes, and lights more screens.
// The order of the steps and the values follow AMD's Linux driver (MIT): dcn32_hwseq.c, dcn32_optc.c, dcn32_hubp.c, dmub_srv.c,
// link_dp_training_8b_10b.c, display_rq_dlg_calc_32.c. What we do in another way, and why, is in core/README.md.
#pragma once
#include "hands.hpp"
#include "screen.hpp"

namespace radeon {

enum class Plug : uint8_t { Port, Hdmi };   // DisplayPort; HDMI and DVI, which speak alike

// A socket on the back of the card, as its BIOS lists it.
struct Socket {
	Plug plug;
	uint8_t sender;   // the part that sends to it
	uint8_t feeler;   // the pin that feels whether something is plugged in
	uint8_t line;     // the thin line over which the screen tells about itself
	uint8_t object;   // the BIOS's number for this kind of socket
};

// A picture that stands on a screen.
struct Shown {
	bool on;
	int8_t socket;    // in the list of sockets, or -1
	Size size;        // `khz` is 0 where the card does not tell it
	uint64_t from;    // where it lies in the card's memory, counted from its beginning
	uint32_t row;     // points from one line to the next
	bool plain;       // four bytes for each point, line after line, the whole picture: we can take it over
};

class Picture : Hands {
public:
	static constexpr uint32_t Most = 4;
	// Our part of the card's memory, after that of Start.
	static constexpr uint64_t Ours = 199 << 20;
	static constexpr uint32_t OursSize = 3 << 20;

	struct Block;
	Picture(const Chip &chip, const Host &host) : Hands(chip, host, Ours) {}

	// Finds the sockets and the pictures that the PC's start left. Changes nothing.
	Answer look();
	uint32_t sockets {0};
	Socket socket[Most];
	Shown shown[Most] {};

	bool plugged(uint32_t which) const;
	// The picture that is on already comes from another place in the card's memory: same size, same screen, nothing flickers.
	Answer turn(uint32_t screen, uint64_t from);

	// Asks a screen about itself. `to` has room for Screen::Blocks blocks. Returns how many bytes came. The picture stays.
	size_t ask(uint32_t which, uint8_t *to);

	// Everything below needs Start to have run. All screens go dark, and the picture part is ours from then on.
	Answer begin();
	bool mine() const { return ours; }
	uint32_t fastest(uint32_t which) const { return socket[which].plug == Plug::Port ? 700000 : 340000; }
	Answer show(uint32_t screen, uint32_t which, const Size &size, uint64_t from, uint32_t row);
	void dark(uint32_t screen);
	// Everything is dark afterwards, and nothing uses the card's memory any more. If only a picture was taken over, it goes back to its old place.
	void end();
	const char *step {"nothing yet"};

private:
	const Part *display {nullptr}, *graphics {nullptr};
	uint32_t base {0};              // the clock that all lines are made from, in kHz
	uint32_t mailed {0};            // how far the mailbox of the small processor is filled
	uint64_t first[Most] {};        // where the pictures of the PC's start came from
	uint8_t read[Most] {};          // which reader brings each picture
	bool moved[Most] {}, ours {false};

	struct Fixed;
	uint32_t reg(const Block &block, uint32_t which, uint32_t further = 0) const;
	void put(const Fixed *list, size_t count, uint32_t which) const;
	using Hands::put;
	uint32_t byte(uint32_t place) const { return rom(place & ~3u) >> (place & 3) * 8 & 0xff; }
	uint32_t pin(uint32_t number, uint32_t &shift) const;
	void findSockets();
	void findPictures();
	Answer wakeProcessor();
	Answer mail(uint32_t kind, uint32_t part, const uint32_t *words, uint32_t count);
	Answer sender(uint32_t which, uint32_t action, uint32_t mode, uint32_t lanes, uint32_t clock);
	Answer clock(uint32_t message, uint32_t value, uint32_t *back = nullptr) const;
	Answer clocks();
	void allDark();
	void prepare();
	void openLine(uint32_t which) const;
	void silent(uint32_t which);
	void still(uint32_t screen, uint32_t reader);
	void reader(uint32_t screen, const Size &size, uint64_t from, uint32_t row) const;
	Answer timing(uint32_t screen, uint32_t which, const Size &size);
	Answer line(uint32_t screen, uint32_t which, const Size &size);
	Answer lesson(uint32_t which, uint32_t lanes, uint32_t speed, const uint8_t *can);
	Answer fresh(uint32_t front, bool port) const;
	bool side(uint32_t which, uint32_t what, uint32_t place, uint8_t *bytes, uint32_t count) const;
	bool sideOnce(uint32_t which, uint32_t what, uint32_t place, uint8_t *bytes, uint32_t count, bool &again) const;
	bool note(uint32_t which, uint32_t place, uint8_t value) const { return side(which, 8, place, &value, 1); }
	bool thin(uint32_t which, uint32_t from, uint8_t *to, uint32_t count) const;
};

}
