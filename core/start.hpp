// Starts a Radeon RX 7600: its firmware, its way to memory, and its queues, up to the first commands. Nothing of macOS is here.
// The steps and values follow AMD's Linux driver (MIT): psp_v13_0.c, smu_v13_0_7_ppt.c, mmhub_v3_0_2.c, gfxhub_v3_0.c, gfx_v11_0.c,
// mes_v11_0.c, sdma_v6_0.c, nbio_v4_3.c. What we leave out, and why, is in core/README.md.
#pragma once
#include "chip.hpp"

namespace radeon {

struct File {
	const uint8_t *data;
	size_t size;
	uint32_t word(size_t at) const;
	bool has(uint32_t at, uint32_t length) const { return length && at <= size && length <= size - at; }
};
// AMD's firmware files, unchanged.
enum FileName { SecurityFile, PowerFile, CopyFile, FetchFile, DrawFile, ComputeFile, SchedulerFile, QueueFile, WakeFile, KeeperFile, Files };
const char *name(FileName);

// What the driver around it gives.
struct Host {
	Bus bus;
	void (*bell)(void *card, uint32_t bell, uint64_t value);   // counted in steps of four bytes
	volatile uint8_t *window;      // the card's memory, as far as the PC sees it
	uint64_t windowSize;
	static constexpr size_t Pages = 8;
	volatile uint8_t *pc;          // pages of the PC's memory that the card may use, one after the other for us
	uint64_t pages[Pages];         // where the card finds each of them
	File files[Files];
	uint8_t speed, lanes;          // of the slot: generation 1 to 5, and 1 to 16 lanes
	void (*say)(void *card, const char *what, uint32_t number);   // may be null
};

struct Hub;      // a memory unit
struct Register;

class Start {
public:
	Start(const Chip &chip, const Host &host) : chip(chip), host(host) {}
	// All steps, one after the other. On any other answer than Ok, `step` says where it stopped.
	Answer run();
	// Gives everything back, so that the card uses nothing of the PC any more. Also right after a start that failed.
	void stop();

	const char *step {"nothing yet"};
	uint32_t securityVersion {0}, powerVersion {0}, powerInterface {0};
	uint64_t features {0};         // what the power processor has switched on

private:
	const Chip &chip;
	const Host &host;
	const Part *bus {nullptr}, *memory {nullptr}, *security {nullptr}, *power {nullptr}, *pins {nullptr}, *graphics {nullptr};
	uint64_t cardStart {0}, cardEnd {0}, offset {0};   // the card's memory in its own addresses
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

	// Registers.
	uint32_t get(uint32_t reg) const;
	void put(uint32_t reg, uint32_t value) const;
	void change(uint32_t reg, uint32_t clear, uint32_t set) const { put(reg, (get(reg) & ~clear) | set); }
	uint32_t at(const Part *part, const Register &place) const;
	Answer waitFor(uint32_t reg, uint32_t mask, uint32_t want, uint32_t milliseconds) const;
	void pause(uint32_t microseconds) const { host.bus.wait(host.bus.card, microseconds); }
	void choose(uint32_t engine, uint32_t pipe, uint32_t user = 0) const;
	void tell(const char *what, uint32_t number) const { if (host.say) host.say(host.bus.card, what, number); }

	// The card's memory. Places are counted from the beginning of our part of it.
	uint64_t address(uint32_t place) const;
	void fill(uint32_t place, size_t size) const;
	void copy(uint32_t place, const uint8_t *from, size_t size) const;
	void word(uint32_t place, uint32_t value) const;
	uint32_t word(uint32_t place) const;
	void arrive() const;           // everything the PC wrote is in the card's memory
	Answer forget(const Hub &hub, const Part *part) const;   // forgets old addresses

	Answer load(uint32_t order, const uint8_t *data, size_t size) const;
	Answer order(const uint32_t *words, size_t count, uint32_t *answer = nullptr);
	Answer ask(uint32_t message, uint32_t value, uint32_t *back = nullptr) const;
	uint32_t rom(uint32_t place) const;              // the card's BIOS
	uint32_t half(uint32_t place) const;             // two bytes of it
	uint32_t biosTable(uint32_t number) const;       // where one of its tables is, or 0
	Answer board(uint32_t to) const;
	void send(uint32_t queue, const uint32_t *words, size_t count);
	Answer waitWord(uint32_t page, uint32_t want) const;
	volatile uint32_t *pcWord(uint32_t place) const { return reinterpret_cast<volatile uint32_t *>(host.pc + place); }
};

}
