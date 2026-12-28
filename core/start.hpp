// Starts a Radeon RX 7600: its firmware, its way to memory, and its queues, up to the first commands. Nothing of macOS is here.
// The steps and values follow AMD's Linux driver (MIT): psp_v13_0.c, smu_v13_0_7_ppt.c, mmhub_v3_0_2.c, gfxhub_v3_0.c, gfx_v11_0.c,
// mes_v11_0.c, sdma_v6_0.c, nbio_v4_3.c. What we leave out, and why, is in core/README.md.
#pragma once
#include "hands.hpp"

namespace radeon {

struct Hub;      // a memory unit

class Start : Hands {
public:
	Start(const Chip &chip, const Host &host) : Hands(chip, host, Ours) {}
	// Our part of the card's memory. The first 192 MB stay free for pictures: at their beginning lies the one that the PC's start left.
	static constexpr uint64_t Ours = 192 << 20;
	static constexpr uint32_t OursSize = 7 << 20;
	// All steps, one after the other. On any other answer than Ok, `step` says where it stopped.
	Answer run();
	// Gives everything back, so that the card uses nothing of the PC any more. Also right after a start that failed.
	void stop();

	const char *step {"nothing yet"};
	uint32_t securityVersion {0}, powerVersion {0}, powerInterface {0};
	uint64_t features {0};         // what the power processor has switched on

private:
	const Part *security {nullptr}, *power {nullptr}, *graphics {nullptr};
	uint64_t offset {0};           // where its memory begins for the memory units themselves
	uint32_t sent {0};             // how many orders the security processor got
	uint32_t written[4] {};        // how far each queue is filled, in words
	bool touched {false}, secured {false}, reserved {false}, powered {false}, hubs[2] {}, running {false};

	Answer look();
	Answer memoryUnit(const Hub &hub, const Part *part);
	Answer secure();
	Answer firmware();
	Answer powerUp();
	Answer wake();
	Answer prepare();
	Answer copyEngines();
	Answer queues();
	Answer firstCopy();
	Answer firstOrder();

	void choose(uint32_t engine, uint32_t pipe, uint32_t user = 0) const;
	Answer forget(const Hub &hub, const Part *part) const;   // forgets old addresses

	Answer load(uint32_t order, const uint8_t *data, size_t size) const;
	Answer order(const uint32_t *words, size_t count, uint32_t *answer = nullptr);
	Answer ask(uint32_t message, uint32_t value, uint32_t *back = nullptr) const;
	Answer board(uint32_t to) const;
	void send(uint32_t queue, const uint32_t *words, size_t count);
	Answer waitWord(uint32_t page, uint32_t want) const;
	volatile uint32_t *pcWord(uint32_t place) const { return reinterpret_cast<volatile uint32_t *>(host.pc + place); }
};

}
