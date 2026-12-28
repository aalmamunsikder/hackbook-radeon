// What a screen says about itself (its EDID), and the sizes it takes. Only sums and lists: no card is needed for this.
#pragma once
#include <stddef.h>
#include <stdint.h>

namespace radeon {

// How a picture is sent: points visible, before, during and after the pulse, across and down.
struct Size {
	uint32_t khz;                // points in a millisecond
	uint16_t wide[4], high[4];
	bool up[2];                  // whether the pulses go up
	uint32_t across() const { return static_cast<uint32_t>(wide[0]) + wide[1] + wide[2] + wide[3]; }
	uint32_t down() const { return static_cast<uint32_t>(high[0]) + high[1] + high[2] + high[3]; }
	uint32_t hertz() const;      // in hundredths
	bool operator==(const Size &other) const;
	bool sound() const;          // can such a picture be sent at all?
};

struct Screen {
	static constexpr size_t Most = 40, Block = 128, Blocks = 2;
	char name[14] {};
	uint16_t width {0}, height {0};   // in centimetres, or 0
	size_t count {0};
	Size sizes[Most];                // the one that the screen prefers comes first

	// False: this is no description of a screen. Sizes faster than `most` (in kHz) are left out.
	bool read(const uint8_t *about, size_t length, uint32_t most);
private:
	void add(const Size &size, uint32_t most);
	void detail(const uint8_t *at, uint32_t most);
};

}
