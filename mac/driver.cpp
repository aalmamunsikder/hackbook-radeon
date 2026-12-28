// The macOS side of our own Radeon driver, for cards where Apple has nothing to build on: RX 7000 first.
// It always reads what chip the card has, and tells it. The start option hbr7000=1 also starts the card (core/start.hpp), =2 also takes over
// the picture that the PC's start left on the screen, =3 also sets other sizes and lights more screens (core/picture.hpp). No real card has
// tried that yet, so all of it is off for everybody else, and macOS goes on with the picture of the PC's start.
#include "driver.hpp"

using namespace radeon;

// AMD's firmware files, unchanged, in the order of FileName; see mac/build.sh.
extern "C" const uint8_t firmwareBegin[];
extern "C" const uint32_t firmwarePlaces[];   // where each file begins, and the end of the last one

OSDefineMetaClassAndStructors(HackbookRadeon7000, IOService)

template <typename Object> static void drop(Object *&object) {
	if (object) object->release();
	object = nullptr;
}

// Two ways into this driver, see Info.plist: beside whoever shows the picture, or as the one who shows it. The start option decides.
IOService *HackbookRadeon7000::probe(IOService *provider, SInt32 *score) {
	uint32_t wanted = 0;
	PE_parse_boot_argn("hbr7000", &wanted, sizeof(wanted));
	level = wanted > AllScreens ? OnlyLook : static_cast<Level>(wanted);
	if (provider->getProperty("HackbookRadeon7000")) return nullptr;     // it did not work before
	return (level >= TakeScreen) == (getProperty("Screens") == kOSBooleanTrue) ? IOService::probe(provider, score) : nullptr;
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
		if (answer == Answer::Ok && level >= StartCard) {
			if (auto missing = begin()) {
				IOLog("HackbookRadeon7000: not started: %s\n", missing);
				setProperty("Start", missing);
				giveBack();
			}
		}
	} else {
		setProperty("Answer", "the card's registers can't be reached");
	}
	// Without a screen of ours, macOS has to find somebody else who shows the picture.
	if (level >= TakeScreen && !(memory && startClock())) {
		card->setProperty("HackbookRadeon7000", "could not take the screen");
		leave();
		return false;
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

// ---- The screens ----

// Where a screen's picture lies in the card's memory. The PC's start puts its own at the beginning, and there it stays.
uint64_t HackbookRadeon7000::from(uint32_t which) const {
	return taken[which] != -1 ? firstPlace : static_cast<uint64_t>(40 + 38 * which) << 20;
}

bool HackbookRadeon7000::openScreens() {
	auto &picture = running->picture;
	auto answer = picture.look();
	IOLog("HackbookRadeon7000: pictures: %s, %u sockets\n", text(answer), picture.sockets);
	setProperty("Pictures", text(answer));
	if (answer != Answer::Ok) return false;
	open = true;
	for (uint32_t i = 0; i < Picture::Most; i++) taken[i] = -1;
	// Did the PC's start leave a picture that we can take over? There can be only one that macOS writes on.
	const Shown *old = nullptr;
	for (uint32_t i = 0; i < Picture::Most && !old; i++) {
		auto &one = picture.shown[i];
		if (one.on) IOLog("HackbookRadeon7000: the PC's start left %u x %u on socket %d at %llx, row %u: %s\n", one.size.wide[0], one.size.high[0], one.socket + 1, one.from, one.row,
			one.plain ? "can be taken over" : "can't be taken over");
		if (!one.on || !one.plain || one.socket < 0 || one.from > 4 << 20 || one.from + static_cast<uint64_t>(one.row) * 4 * one.size.high[0] > 40 << 20) continue;
		taken[one.socket] = static_cast<int>(i), firstPlace = one.from, old = &one;
	}
	if (!old && level == TakeScreen) return false;
	bool console = card->getProperty("AAPL,boot-display") != nullptr;
	bool any = false;
	for (uint32_t i = 0; i < picture.sockets; i++) {
		there[i] = picture.plugged(i);
		if (level == TakeScreen && taken[i] < 0) continue;
		auto mine = taken[i] >= 0 ? &picture.shown[taken[i]] : nullptr;
		auto screen = new HackbookScreen;
		if (!screen) continue;
		bool more = level == AllScreens && !(mine && mine->row % 64);
		if (mine) wishes[i] = {true, mine->size, mine->row};
		bool good = screen->begin(this, i, mine, more, mine && console);
		if (good) {
			screen->setProperty(kIOFBDependentIDKey, card->getRegistryEntryID(), 64);
			screen->setProperty(kIOFBDependentIndexKey, i, 32);
			good = screen->attach(this);
			if (good && !screen->start(this)) screen->detach(this), good = false;
		}
		if (good) screens[i] = screen, any = true;
		else screen->release();
	}
	return any;
}

bool HackbookRadeon7000::startClock() {
	lock = IOLockAlloc();
	work = IOWorkLoop::workLoop();
	clock = IOTimerEventSource::timerEventSource(this, [](OSObject *me, IOTimerEventSource *) { static_cast<HackbookRadeon7000 *>(me)->tick(); });
	if (!lock || !work || !clock || work->addEventSource(clock) != kIOReturnSuccess) return false;
	HackbookScreen::wake();
	clock->setTimeoutMS(250);
	return true;
}

// First it waits for Apple's screen part, then it looks for changes.
void HackbookRadeon7000::tick() {
	if (open) return lookAtPlugs();
	const char *problem = nullptr;
	if (HackbookScreen::possible(problem)) {
		if (openScreens()) {
			registerService();
			clock->setTimeoutMS(1000);
			return;
		}
		problem = "no screen could be opened";
	} else if (!problem) {
		if (++waited % 40 == 0) HackbookScreen::wake();
		if (waited < 480) return static_cast<void>(clock->setTimeoutMS(250));
		problem = "Apple's screen part did not come";
	}
	// Somebody else has to show the picture.
	IOLog("HackbookRadeon7000: the screens stay with macOS: %s\n", problem);
	card->setProperty("HackbookRadeon7000", problem);
	card->registerService();
	terminate();
}

bool HackbookRadeon7000::standing(uint32_t which, const Size &size) const {
	auto &picture = running->picture;
	auto at = picture.mine() ? static_cast<int>(which) : taken[which];
	if (at < 0 || !picture.shown[at].on) return false;
	auto &now = picture.shown[at].size;
	for (int i = 0; i < 4; i++)
		if (now.wide[i] != size.wide[i] || now.high[i] != size.high[i]) return false;
	return !picture.mine() || now.khz == size.khz;
}

IOReturn HackbookRadeon7000::show(uint32_t which, const Size &size, uint32_t row) {
	auto &picture = running->picture;
	IOLockLock(lock);
	auto result = kIOReturnSuccess;
	auto before = wishes[which];
	wishes[which] = {true, size, row};
	if (!open) result = kIOReturnOffline;
	else if (standing(which, size) || !picture.plugged(which)) {}   // nothing to do, or nobody who would see it
	else if (level < AllScreens) result = kIOReturnUnsupportedMode, wishes[which] = before;
	else {
		bool all = !picture.mine();            // the first time everything goes dark, and all have to be lit again
		auto answer = all ? picture.begin() : Answer::Ok;
		auto light = [&](uint32_t i) {
			auto &wish = wishes[i];
			auto length = static_cast<uint64_t>(wish.row) * 4 * wish.size.high[0];
			if (i == which && length <= running->host.windowSize) memset(const_cast<uint8_t *>(running->host.window) + from(i), 0, length);
			auto answer = picture.show(i, i, wish.size, from(i), wish.row);
			IOLog("HackbookRadeon7000: socket %u: %u x %u at %u.%02u Hz: %s%s%s\n", i + 1, wish.size.wide[0], wish.size.high[0], wish.size.hertz() / 100, wish.size.hertz() % 100,
				text(answer), answer == Answer::Ok ? "" : ", at ", answer == Answer::Ok ? "" : picture.step);
			return answer;
		};
		if (answer != Answer::Ok) IOLog("HackbookRadeon7000: the picture part can't be started: %s, at %s\n", text(answer), picture.step);
		for (uint32_t i = 0; i < picture.sockets && all && answer == Answer::Ok; i++)
			if (i != which && wishes[i].on && picture.plugged(i)) light(i);
		if (answer == Answer::Ok) answer = light(which);
		if (answer != Answer::Ok) {
			result = kIOReturnIOError;
			wishes[which] = before;
			if (before.on) light(which);           // back to what it could show
		}
	}
	IOLockUnlock(lock);
	return result;
}

void HackbookRadeon7000::dark(uint32_t which) {
	IOLockLock(lock);
	if (open && running->picture.mine()) running->picture.dark(which);
	IOLockUnlock(lock);
}

bool HackbookRadeon7000::plugged(uint32_t which) {
	IOLockLock(lock);
	bool yes = open && running->picture.plugged(which);
	IOLockUnlock(lock);
	return yes;
}

size_t HackbookRadeon7000::ask(uint32_t which, uint8_t *about) {
	IOLockLock(lock);
	auto length = open ? running->picture.ask(which, about) : 0;
	IOLockUnlock(lock);
	return length;
}

IODeviceMemory *HackbookRadeon7000::place(uint32_t which, uint64_t length) {
	auto whole = card->getDeviceMemoryWithRegister(kIOPCIConfigBaseAddress0);
	return whole ? IODeviceMemory::withSubRange(whole, from(which), length) : nullptr;
}

// Is there something new in a socket? The card could say so by itself, but for that it would have to be allowed to interrupt the PC.
void HackbookRadeon7000::lookAtPlugs() {
	bool news[Picture::Most] {};
	IOLockLock(lock);
	for (uint32_t i = 0; i < running->picture.sockets && open; i++) {
		if (!screens[i] || running->picture.plugged(i) == there[i]) continue;
		there[i] = !there[i], news[i] = true;
		if (!there[i]) taken[i] = taken[i] < 0 ? -1 : Lost;   // a screen that comes back has to be lit again
		if (!there[i] && running->picture.mine()) running->picture.dark(i);
	}
	bool more = open;
	IOLockUnlock(lock);
	for (uint32_t i = 0; i < Picture::Most; i++)
		if (news[i]) {
			IOLog("HackbookRadeon7000: socket %u: %s\n", i + 1, there[i] ? "plugged in" : "pulled out");
			screens[i]->plugChanged();
		}
	if (more) clock->setTimeoutMS(1000);
}

void HackbookRadeon7000::closeScreens() {
	if (clock) {
		clock->cancelTimeout();
		clock->disable();
		if (work) work->removeEventSource(clock);
	}
	if (lock) {
		IOLockLock(lock);
		if (open) running->picture.end();
		open = false;
		IOLockUnlock(lock);
	}
	drop(clock);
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
	closeScreens();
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
	leave();
	IOService::stop(provider);
}

void HackbookRadeon7000::leave() {
	giveBack();
	if (initialized) PMstop();
	for (auto &screen : screens) drop(screen);
	delete running;
	running = nullptr;
	drop(registers);
	drop(work);
	if (lock) IOLockFree(lock);
	lock = nullptr;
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
