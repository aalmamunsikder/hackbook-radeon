// The macOS side of our own Radeon driver, for cards where Apple has nothing to build on: RX 7000 first.
// It always reads what chip the card has, and tells it. Only with the start option hbr7000=1 does it also start the card (core/start.hpp):
// no real card has tried that yet, so it is off for everybody else, and macOS goes on with the picture of the PC's start.
#include <IOKit/IOBufferMemoryDescriptor.h>
#include <IOKit/IODMACommand.h>
#include <IOKit/IOLib.h>
#include <IOKit/IOMapper.h>
#include <IOKit/pci/IOPCIDevice.h>
#include <pexpert/pexpert.h>
#include "../core/start.hpp"

using namespace radeon;

// AMD's firmware files, unchanged, in the order of FileName; see mac/build.sh.
extern "C" const uint8_t firmwareBegin[];
extern "C" const uint32_t firmwarePlaces[];   // where each file begins, and the end of the last one

// The window with the card's registers.
struct Window {
	volatile uint32_t *at;
	uint32_t count;
	volatile uint32_t *bells;
	uint32_t bellCount;
};

// Everything that has to stay while the card runs. Too big for the stack.
struct Running {
	Chip chip {};
	Host host {};
	Window window {};
	Start start {chip, host};
};

class HackbookRadeon7000 : public IOService {
	OSDeclareDefaultStructors(HackbookRadeon7000)

public:
	bool start(IOService *provider) override;
	void stop(IOService *provider) override;
	void systemWillShutdown(IOOptionBits specifier) override;

private:
	IOPCIDevice *card;
	IOMemoryMap *registers, *memory, *bells;
	IOBufferMemoryDescriptor *pages;
	IODMACommand *way;       // how the card reaches those pages
	bool ready, wasMaster;
	Running *running;

	void tell(const Chip &chip, Answer answer);
	const char *begin();     // starts the card; says what is missing, or nullptr
	void slot(uint8_t &speed, uint8_t &lanes) const;
	void giveBack();         // the card stops, and uses nothing of the PC any more
};
OSDefineMetaClassAndStructors(HackbookRadeon7000, IOService)

template <typename Object> static void drop(Object *&object) {
	if (object) object->release();
	object = nullptr;
}

bool HackbookRadeon7000::start(IOService *provider) {
	if (!IOService::start(provider)) return false;
	card = OSDynamicCast(IOPCIDevice, provider);
	if (!card) return false;
	// The PC's firmware has switched the card on. If not, it stays off.
	if (!(card->configRead16(kIOPCIConfigCommand) & kIOPCICommandMemorySpace)) {
		setProperty("Answer", "the card is switched off");
		registerService();
		return true;
	}
	registers = card->mapDeviceMemoryWithRegister(kIOPCIConfigBaseAddress5);
	running = new Running;
	if (registers && running) {
		auto &window = running->window;
		window.at = reinterpret_cast<volatile uint32_t *>(registers->getVirtualAddress());
		window.count = static_cast<uint32_t>(registers->getLength() / 4);
		running->host.bus = {&window,
			[](void *card, uint32_t reg) -> uint32_t {
				auto window = static_cast<Window *>(card);
				return reg < window->count ? window->at[reg] : 0xffffffff;
			},
			[](void *card, uint32_t reg, uint32_t value) {
				auto window = static_cast<Window *>(card);
				if (reg < window->count) window->at[reg] = value;
			},
			[](void *, uint32_t microseconds) {
				if (microseconds < 1000) IODelay(microseconds);
				else IOSleep((microseconds + 999) / 1000);
			}};
		auto answer = running->chip.read(running->host.bus);
		tell(running->chip, answer);
		uint32_t wanted = 0;
		if (answer == Answer::Ok && PE_parse_boot_argn("hbr7000", &wanted, sizeof(wanted)) && wanted == 1) {
			if (auto missing = begin()) {
				IOLog("HackbookRadeon7000: not started: %s\n", missing);
				setProperty("Start", missing);
				giveBack();
			}
		}
	} else {
		setProperty("Answer", "the card's registers can't be reached");
	}
	registerService();
	return true;
}

const char *HackbookRadeon7000::begin() {
	auto &host = running->host;
	auto &window = running->window;
	// The card's memory: only the first 256 MB of it are needed here.
	static constexpr uint64_t Most = 256 << 20;
	auto whole = card->getDeviceMemoryWithRegister(kIOPCIConfigBaseAddress0);
	if (whole) {
		host.windowSize = whole->getLength() < Most ? whole->getLength() : Most;
		memory = whole->createMappingInTask(kernel_task, 0, kIOMapAnywhere | kIOMapWriteCombineCache, 0, host.windowSize);
	}
	if (!memory) return "the card's memory can't be reached";
	host.window = reinterpret_cast<volatile uint8_t *>(memory->getVirtualAddress());
	bells = card->mapDeviceMemoryWithRegister(kIOPCIConfigBaseAddress2);
	if (!bells) return "the card's bells can't be reached";
	window.bells = reinterpret_cast<volatile uint32_t *>(bells->getVirtualAddress());
	window.bellCount = static_cast<uint32_t>(bells->getLength() / 4);
	host.bell = [](void *card, uint32_t bell, uint64_t value) {
		auto window = static_cast<Window *>(card);
		if (bell + 1 < window->bellCount) *reinterpret_cast<volatile uint64_t *>(window->bells + bell) = value;
	};

	// Pages of the PC's memory, and the addresses under which the card finds them: behind an IOMMU these are others than ours.
	static constexpr uint32_t Size = Host::Pages * 4096;
	pages = IOBufferMemoryDescriptor::inTaskWithPhysicalMask(kernel_task, kIODirectionInOut, Size, 0xffffffff000ull);
	if (!pages) return "no memory for the card";
	bzero(pages->getBytesNoCopy(), Size);
	host.pc = static_cast<volatile uint8_t *>(pages->getBytesNoCopy());
	auto mapper = IOMapper::copyMapperForDevice(card);
	way = IODMACommand::withSpecification(kIODMACommandOutputHost64, 44, 4096, IODMACommand::kMapped, 0, 4096, mapper);
	if (mapper) mapper->release();
	if (!way || way->setMemoryDescriptor(pages, false) != kIOReturnSuccess) return "no way for the card to the PC's memory";
	if (way->prepare() != kIOReturnSuccess) return "no way for the card to the PC's memory";
	ready = true;
	UInt64 at = 0;
	for (auto &page : host.pages) {
		IODMACommand::Segment64 piece {};
		UInt32 count = 1;
		if (way->gen64IOVMSegments(&at, &piece, &count) != kIOReturnSuccess || count != 1 || piece.fLength != 4096) return "the PC's memory lies in too small pieces";
		page = piece.fIOVMAddr;
	}

	for (size_t i = 0; i < Files; i++) host.files[i] = {firmwareBegin + firmwarePlaces[i], firmwarePlaces[i + 1] - firmwarePlaces[i]};
	slot(host.speed, host.lanes);
	host.say = [](void *, const char *what, uint32_t number) { IOLog("HackbookRadeon7000:   %s: %x\n", what, number); };

	// From here on the card may read and write the PC's memory. macOS has to tell us before it restarts, so that this ends in time.
	PMinit();
	card->joinPMtree(this);
	wasMaster = card->setBusMasterEnable(true);
	auto answer = running->start.run();
	auto &start = running->start;
	IOLog("HackbookRadeon7000: start: %s, at %s; slot: generation %u, %u lanes\n", text(answer), start.step, host.speed, host.lanes);
	setProperty("Start", text(answer));
	setProperty("Start came to", start.step);
	setProperty("Version of the security processor", start.securityVersion, 32);
	setProperty("Version of the power processor", start.powerVersion, 32);
	setProperty("Switched on by the power processor", start.features, 64);
	if (answer != Answer::Ok) giveBack();
	return nullptr;
}

// The slowest piece of the way from the PC to the card counts. Many cards have a switch of their own on them, so all bridges are asked.
void HackbookRadeon7000::slot(uint8_t &speed, uint8_t &lanes) const {
	speed = 0, lanes = 0;
	for (IORegistryEntry *entry = card; entry; entry = entry->getParentEntry(gIOServicePlane)) {
		auto device = OSDynamicCast(IOPCIDevice, entry);
		UInt8 at = 0;
		if (!device || !device->findPCICapability(kIOPCIPCIExpressCapability, &at) || !at) continue;
		auto can = device->configRead32(at + 0x0c);   // what the link can do at most
		auto now = device->configRead16(at + 0x12);   // the lanes in use now; the speed changes, the lanes stay
		uint8_t itsSpeed = can & 0xf, itsLanes = (now >> 4 & 0x3f) ?: (can >> 4 & 0x3f);
		if (itsSpeed && (!speed || itsSpeed < speed)) speed = itsSpeed;
		if (itsLanes && (!lanes || itsLanes < lanes)) lanes = itsLanes;
	}
	if (!speed) speed = 1;
	if (!lanes) lanes = 1;
}

void HackbookRadeon7000::giveBack() {
	if (running && memory) running->start.stop();
	if (ready) {
		if (!wasMaster) card->setBusMasterEnable(false);
		way->complete();
		ready = false;
	}
	if (way) way->clearMemoryDescriptor();
	drop(way);
	drop(pages);
	drop(bells);
	drop(memory);
}

void HackbookRadeon7000::systemWillShutdown(IOOptionBits specifier) {
	giveBack();
	IOService::systemWillShutdown(specifier);
}

void HackbookRadeon7000::stop(IOService *provider) {
	giveBack();
	if (initialized) PMstop();
	delete running;
	running = nullptr;
	drop(registers);
	IOService::stop(provider);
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
