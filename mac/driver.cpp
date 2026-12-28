// The macOS side of our own Radeon driver, for cards where Apple has nothing to build on: RX 7000 first.
// Step 1: it reads what chip the card has, tells it, and changes nothing. macOS goes on with the picture of the PC's start.
#include <IOKit/IOLib.h>
#include <IOKit/pci/IOPCIDevice.h>
#include "../core/chip.hpp"

using namespace radeon;

class HackbookRadeon7000 : public IOService {
	OSDeclareDefaultStructors(HackbookRadeon7000)

public:
	bool start(IOService *provider) override;

private:
	void tell(const Chip &chip, Answer answer);
};
OSDefineMetaClassAndStructors(HackbookRadeon7000, IOService)

// The window with the card's registers.
struct Window {
	volatile uint32_t *at;
	uint32_t count;
};

bool HackbookRadeon7000::start(IOService *provider) {
	if (!IOService::start(provider)) return false;
	auto card = OSDynamicCast(IOPCIDevice, provider);
	if (!card) return false;
	// The PC's firmware has switched the card on. If not, it stays off: this step changes nothing.
	if (!(card->configRead16(kIOPCIConfigCommand) & kIOPCICommandMemorySpace)) {
		setProperty("Answer", "the card is switched off");
		registerService();
		return true;
	}
	auto map = card->mapDeviceMemoryWithRegister(kIOPCIConfigBaseAddress5);
	auto chip = new Chip;   // too big for the stack
	if (map && chip) {
		Window window {reinterpret_cast<volatile uint32_t *>(map->getVirtualAddress()), static_cast<uint32_t>(map->getLength() / 4)};
		Bus bus {&window,
			[](void *card, uint32_t reg) -> uint32_t {
				auto window = static_cast<Window *>(card);
				return reg < window->count ? window->at[reg] : 0xffffffff;
			},
			[](void *card, uint32_t reg, uint32_t value) {
				auto window = static_cast<Window *>(card);
				if (reg < window->count) window->at[reg] = value;
			},
			[](void *, uint32_t microseconds) { IOSleep((microseconds + 999) / 1000); }};
		tell(*chip, chip->read(bus));
	} else {
		setProperty("Answer", "the card's registers can't be reached");
	}
	delete chip;
	if (map) map->release();
	registerService();
	return true;
}

void HackbookRadeon7000::tell(const Chip &chip, Answer answer) {
	IOLog("HackbookRadeon7000: %s, %s, %u MB\n", text(answer), chip.known() ? chip.known() : "not a chip for this driver", chip.memory);
	setProperty("Answer", text(answer));
	setProperty("Memory MB", chip.memory, 32);
	if (answer != Answer::Ok) return;
	setProperty("Chip", chip.known() ? chip.known() : "not a chip for this driver");
	setProperty("Compute units", chip.shape.units(), 32);
	setProperty("Table", const_cast<uint8_t *>(chip.table), TableSize);
	if (auto parts = OSArray::withCapacity(static_cast<unsigned>(chip.count))) {
		for (size_t i = 0; i < chip.count; i++) {
			auto &part = chip.parts[i];
			char line[64];
			snprintf(line, sizeof(line), "%u.%u: %u.%u.%u at %x", static_cast<unsigned>(part.kind), part.instance, part.version.major,
				part.version.minor, part.version.revision, part.bases ? part.base[0] : 0);
			if (auto string = OSString::withCString(line)) {
				parts->setObject(string);
				string->release();
			}
		}
		setProperty("Parts", parts);
		parts->release();
	}
}
