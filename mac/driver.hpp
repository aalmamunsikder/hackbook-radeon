// The macOS side of our own Radeon driver: the card, and a screen for each of its sockets.
#pragma once
#include <IOKit/IOBufferMemoryDescriptor.h>
#include <IOKit/IODMACommand.h>
#include <IOKit/IOLib.h>
#include <IOKit/IOMapper.h>
#include <IOKit/IOTimerEventSource.h>
#include <IOKit/IOWorkLoop.h>
#include <IOKit/graphics/IOFramebuffer.h>
#include <IOKit/pci/IOPCIDevice.h>
#include <pexpert/pexpert.h>
#include "../core/picture.hpp"
#include "../core/start.hpp"


// The window with the card's registers.
struct Window {
	volatile uint32_t *at;
	uint32_t count;
	volatile uint32_t *bells;
	uint32_t bellCount;
};

// Everything that has to stay while the card runs. Too big for the stack.
struct Running {
	radeon::Chip chip {};
	radeon::Host host {};
	Window window {};
	radeon::Start start {chip, host};
	radeon::Picture picture {chip, host};
};

class HackbookScreen;

// How far to go, from the start option hbr7000=<number>. Each step holds more that no real card has tried yet.
enum Level : uint32_t { OnlyLook, StartCard, TakeScreen, AllScreens };

class HackbookRadeon7000 : public IOService {
	OSDeclareDefaultStructors(HackbookRadeon7000)

public:
	IOService *probe(IOService *provider, SInt32 *score) override;
	bool start(IOService *provider) override;
	void stop(IOService *provider) override;
	void systemWillShutdown(IOOptionBits specifier) override;

	// For the screens. One at a time: each of these waits for the one before.
	IOReturn show(uint32_t which, const radeon::Size &size, uint32_t row);
	void dark(uint32_t which);
	bool plugged(uint32_t which);
	size_t ask(uint32_t which, uint8_t *about);
	uint32_t fastest(uint32_t which) const { return running->picture.fastest(which); }
	IODeviceMemory *place(uint32_t which, uint64_t length);     // the memory of a screen's picture

private:
	IOPCIDevice *card;
	IOMemoryMap *registers, *memory, *bells;
	IOBufferMemoryDescriptor *pages;
	IODMACommand *way;       // how the card reaches those pages
	bool ready, wasMaster;
	Running *running;
	Level level;
	IOLock *lock;
	IOWorkLoop *work;
	IOTimerEventSource *clock;
	HackbookScreen *screens[radeon::Picture::Most];
	bool there[radeon::Picture::Most];     // whether something is plugged in, when we looked last
	int taken[radeon::Picture::Most];      // which picture of the PC's start is on this socket, or -1; Lost: it was, until the screen was pulled out
	static constexpr int Lost = -2;
	struct Wish { bool on; radeon::Size size; uint32_t row; } wishes[radeon::Picture::Most];
	uint64_t firstPlace;     // where that picture lies
	uint32_t waited;         // for Apple's screen part, in quarters of a second
	bool open;               // the screens may use the card

	void tell(const radeon::Chip &chip, radeon::Answer answer);
	const char *begin();     // starts the card; says what is missing, or nullptr
	void slot(uint8_t &speed, uint8_t &lanes) const;
	bool startClock();
	void tick();
	bool openScreens();
	void closeScreens();
	void lookAtPlugs();
	bool standing(uint32_t which, const radeon::Size &size) const;
	uint64_t from(uint32_t which) const;
	void leave();
	void giveBack();         // the card stops, and uses nothing of the PC any more
};

// A socket of the card, as macOS sees it. Without a 3D part of our own, macOS draws every picture itself, into the card's memory.
// Apple's IOFramebuffer is not there yet when this driver is loaded, so this class is no class of its own for macOS: see later.cpp.
class HackbookScreen : public IOFramebuffer {
	virtual ~HackbookScreen() {}
	static const OSMetaClass *kind();
	void dress();                // puts Apple's functions into the places that we don't answer ourselves

public:
	HackbookScreen() : IOFramebuffer(kind()) { dress(); }
	static bool possible(const char *&problem);     // is Apple's screen part there?
	static void wake();                             // asks macOS to load it
	static size_t opens() { return place(&HackbookScreen::open); }
	static size_t functions() { return place(&HackbookScreen::last); }

	// `taken`: the picture that the PC's start left there, or nullptr. `more`: whether other sizes may be tried.
	bool begin(HackbookRadeon7000 *owner, uint32_t which, const radeon::Shown *taken, bool more, bool console);
	void plugChanged();          // something was plugged in or pulled out
	void learn();                // asks the screen what it can show

	IOReturn enableController() override { return kIOReturnSuccess; }
	bool isConsoleDevice() override { return console; }
	IODeviceMemory *getApertureRange(IOPixelAperture aperture) override;
	const char *getPixelFormats() override;
	IOItemCount getDisplayModeCount() override;
	IOReturn getDisplayModes(IODisplayModeID *all) override;
	IOReturn getInformationForDisplayMode(IODisplayModeID mode, IODisplayModeInformation *info) override;
	UInt64 getPixelFormatsForDisplayMode(IODisplayModeID, IOIndex) override { return 0; }
	IOReturn getPixelInformation(IODisplayModeID mode, IOIndex depth, IOPixelAperture aperture, IOPixelInformation *info) override;
	IOReturn getTimingInfoForDisplayMode(IODisplayModeID mode, IOTimingInformation *info) override;
	IOReturn getCurrentDisplayMode(IODisplayModeID *mode, IOIndex *depth) override;
	IOReturn setDisplayMode(IODisplayModeID mode, IOIndex depth) override;
	IOReturn getStartupDisplayMode(IODisplayModeID *mode, IOIndex *depth) override;
	IOReturn getAttribute(IOSelect attribute, uintptr_t *value) override;
	IOReturn getAttributeForConnection(IOIndex connect, IOSelect attribute, uintptr_t *value) override;
	IOReturn setAttributeForConnection(IOIndex connect, IOSelect attribute, uintptr_t value) override;
	bool hasDDCConnect(IOIndex) override { return length != 0; }
	IOReturn getDDCBlock(IOIndex connect, UInt32 number, IOSelect type, IOOptionBits options, UInt8 *data, IOByteCount *size) override;
	IOReturn registerForInterruptType(IOSelect type, IOFBInterruptProc proc, OSObject *target, void *reference, void **interrupt) override;
	IOReturn unregisterInterrupt(void *interrupt) override;
	IOReturn setInterruptState(void *, UInt32) override { return kIOReturnSuccess; }

private:
	virtual void last() {}       // only marks the end of Apple's table
	template <typename Function> static size_t place(Function function) {
		uintptr_t parts[2];
		static_assert(sizeof(function) == sizeof(parts), "the place and the shift");
		memcpy(parts, &function, sizeof(parts));
		return (parts[0] - 1) / sizeof(void *);
	}

	HackbookRadeon7000 *owner;
	uint32_t which;
	bool console, more, asleep;
	volatile bool stale;         // the screen was changed for another one
	radeon::Shown taken;
	radeon::Size first;          // the size that the PC's start chose, and its row; 0: there was none
	uint32_t firstRow;
	radeon::Screen screen;
	uint8_t about[radeon::Screen::Blocks * radeon::Screen::Block];
	size_t length;
	IODisplayModeID now;         // counted from 1
	IOFBInterruptProc changed;   // whom to tell about plugs
	OSObject *changedTarget;
	void *changedReference;

	const radeon::Size *size(IODisplayModeID mode) const { return mode >= 1 && static_cast<size_t>(mode) <= screen.count ? &screen.sizes[mode - 1] : nullptr; }
	uint32_t row(const radeon::Size &size) const;
};
