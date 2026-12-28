// A socket of the card, as macOS sees it (IOFramebuffer). What to do on the card itself is in core/picture.cpp.
#include "driver.hpp"

using namespace radeon;

#define super IOFramebuffer

// For a screen that says nothing about itself: sizes that nearly every screen takes.
static constexpr Size Common[] {
	{65000, {1024, 24, 136, 160}, {768, 3, 6, 29}, {false, false}}, {74250, {1280, 110, 40, 220}, {720, 5, 5, 20}, {true, true}},
	{148500, {1920, 88, 44, 148}, {1080, 4, 5, 36}, {true, true}},
};
static constexpr uint64_t MostBytes = 36 << 20;   // one picture; see HackbookRadeon7000::from

static bool alike(const Size &one, const Size &other) {   // the same picture, perhaps with a clock that the card doesn't tell
	for (int i = 0; i < 4; i++)
		if (one.wide[i] != other.wide[i] || one.high[i] != other.high[i]) return false;
	return true;
}

bool HackbookScreen::begin(HackbookRadeon7000 *owner, uint32_t which, const Shown *taken, bool more, bool console) {
	if (!super::init()) return false;
	this->owner = owner, this->which = which, this->more = more, this->console = console;
	if (taken) this->taken = *taken, first = taken->size, firstRow = taken->row;
	now = 1;
	learn();
	setProperty("Socket", which + 1, 32);
	return true;
}

void HackbookScreen::learn() {
	stale = false;
	length = owner->plugged(which) ? owner->ask(which, about) : 0;
	if (length && !screen.read(about, length, owner->fastest(which))) length = 0;
	if (!length) {
		screen.count = 0;
		for (auto &size : Common) screen.sizes[screen.count++] = size;
	}
	size_t kept = 0;
	for (size_t i = 0; i < screen.count; i++)
		if (static_cast<uint64_t>(row(screen.sizes[i])) * 4 * screen.sizes[i].high[0] <= MostBytes) screen.sizes[kept++] = screen.sizes[i];
	screen.count = kept;
	if (taken.on) {
		size_t same = 0;
		while (same < screen.count && !alike(screen.sizes[same], taken.size)) same++;
		auto size = same < screen.count ? screen.sizes[same] : taken.size;
		if (!size.khz) size.khz = size.across() * size.down() / 1000 * 60;   // the card does not tell it: the usual one
		if (!more) screen.count = same = 0;
		if (same == screen.count && screen.count < Screen::Most) screen.count++;
		if (same < screen.count) screen.sizes[same] = size, now = static_cast<IODisplayModeID>(same + 1);
		if (more) taken.on = false;   // from now on macOS decides
	}
	if (static_cast<size_t>(now) > screen.count) now = 1;
	IOLog("HackbookRadeon7000: socket %u: %s, %u sizes, best %u x %u\n", which + 1, length ? screen.name : "nothing that tells about itself",
		static_cast<unsigned>(screen.count), screen.count ? screen.sizes[0].wide[0] : 0, screen.count ? screen.sizes[0].high[0] : 0);
}

uint32_t HackbookScreen::row(const Size &size) const { return firstRow && alike(size, first) ? firstRow : (size.wide[0] + 63u) & ~63u; }

// ---- What macOS asks ----

IODeviceMemory *HackbookScreen::getApertureRange(IOPixelAperture aperture) {
	auto one = size(now);
	return aperture == kIOFBSystemAperture && one ? owner->place(which, static_cast<uint64_t>(row(*one)) * 4 * one->high[0]) : nullptr;
}

const char *HackbookScreen::getPixelFormats() { return IO32BitDirectPixels "\0"; }

IOItemCount HackbookScreen::getDisplayModeCount() { return static_cast<IOItemCount>(screen.count); }

IOReturn HackbookScreen::getDisplayModes(IODisplayModeID *all) {
	for (size_t i = 0; i < screen.count; i++) all[i] = static_cast<IODisplayModeID>(i + 1);
	return kIOReturnSuccess;
}

IOReturn HackbookScreen::getInformationForDisplayMode(IODisplayModeID mode, IODisplayModeInformation *info) {
	auto one = size(mode);
	if (!one || !info) return kIOReturnBadArgument;
	bzero(info, sizeof(*info));
	info->nominalWidth = one->wide[0], info->nominalHeight = one->high[0];
	info->refreshRate = static_cast<IOFixed1616>((static_cast<uint64_t>(one->hertz()) << 16) / 100);
	info->flags = kDisplayModeValidFlag | kDisplayModeSafeFlag | (mode == 1 ? kDisplayModeDefaultFlag | kDisplayModeNativeFlag : 0);
	info->imageWidth = static_cast<UInt16>(screen.width * 10), info->imageHeight = static_cast<UInt16>(screen.height * 10);
	return kIOReturnSuccess;
}

IOReturn HackbookScreen::getPixelInformation(IODisplayModeID mode, IOIndex depth, IOPixelAperture aperture, IOPixelInformation *info) {
	auto one = size(mode);
	if (!one || !info || depth) return kIOReturnBadArgument;
	if (aperture != kIOFBSystemAperture) return kIOReturnUnsupportedMode;
	bzero(info, sizeof(*info));
	info->bytesPerRow = row(*one) * 4;
	info->bitsPerPixel = 32, info->pixelType = kIORGBDirectPixels, info->componentCount = 3, info->bitsPerComponent = 8;
	info->componentMasks[0] = 0xff0000, info->componentMasks[1] = 0xff00, info->componentMasks[2] = 0xff;
	strlcpy(info->pixelFormat, IO32BitDirectPixels, sizeof(info->pixelFormat));
	info->activeWidth = one->wide[0], info->activeHeight = one->high[0];
	return kIOReturnSuccess;
}

IOReturn HackbookScreen::getTimingInfoForDisplayMode(IODisplayModeID mode, IOTimingInformation *info) {
	auto one = size(mode);
	if (!one || !info) return kIOReturnBadArgument;
	bzero(info, sizeof(*info));
	info->appleTimingID = kIOTimingIDInvalid;
	info->flags = kIODetailedTimingValid;
	auto &to = info->detailedInfo.v2;
	to.pixelClock = to.minPixelClock = to.maxPixelClock = one->khz * 1000ull;
	to.horizontalActive = one->wide[0], to.horizontalBlanking = one->across() - one->wide[0], to.horizontalSyncOffset = one->wide[1], to.horizontalSyncPulseWidth = one->wide[2];
	to.verticalActive = one->high[0], to.verticalBlanking = one->down() - one->high[0], to.verticalSyncOffset = one->high[1], to.verticalSyncPulseWidth = one->high[2];
	to.horizontalSyncConfig = one->up[0] ? kIOSyncPositivePolarity : 0, to.verticalSyncConfig = one->up[1] ? kIOSyncPositivePolarity : 0;
	to.numLinks = 1;
	return kIOReturnSuccess;
}

IOReturn HackbookScreen::getCurrentDisplayMode(IODisplayModeID *mode, IOIndex *depth) {
	if (mode) *mode = now;
	if (depth) *depth = 0;
	return kIOReturnSuccess;
}
IOReturn HackbookScreen::getStartupDisplayMode(IODisplayModeID *mode, IOIndex *depth) { return getCurrentDisplayMode(mode, depth); }

IOReturn HackbookScreen::setDisplayMode(IODisplayModeID mode, IOIndex depth) {
	auto one = size(mode);
	if (!one || depth) return kIOReturnUnsupportedMode;
	auto answer = owner->show(which, *one, row(*one));
	if (answer == kIOReturnSuccess) now = mode;
	return answer;
}

IOReturn HackbookScreen::getAttribute(IOSelect attribute, uintptr_t *value) {
	if (attribute != kIOHardwareCursorAttribute) return super::getAttribute(attribute, value);
	if (value) *value = 0;        // macOS draws the pointer itself
	return kIOReturnSuccess;
}

IOReturn HackbookScreen::getAttributeForConnection(IOIndex connect, IOSelect attribute, uintptr_t *value) {
	if (stale) learn();
	switch (attribute) {
		case kConnectionEnable: case kConnectionCheckEnable:
			if (value) *value = owner->plugged(which);
			return kIOReturnSuccess;
		case kConnectionFlags:
			if (value) *value = 0;
			return kIOReturnSuccess;
		case kConnectionChanged: case kConnectionSupportsHLDDCSense: return kIOReturnSuccess;
		default: return super::getAttributeForConnection(connect, attribute, value);
	}
}

IOReturn HackbookScreen::setAttributeForConnection(IOIndex connect, IOSelect attribute, uintptr_t value) {
	switch (attribute) {
		case kConnectionPower:
			if (!more) return kIOReturnSuccess;
			if (!value && !asleep) asleep = true, owner->dark(which);
			else if (value && asleep) {
				asleep = false;
				if (auto one = size(now)) owner->show(which, *one, row(*one));
			}
			return kIOReturnSuccess;
		case kConnectionProbe: case kConnectionEnable: return kIOReturnSuccess;
		default: return super::setAttributeForConnection(connect, attribute, value);
	}
}

IOReturn HackbookScreen::getDDCBlock(IOIndex, UInt32 number, IOSelect type, IOOptionBits, UInt8 *data, IOByteCount *size) {
	if (type != kIODDCBlockTypeEDID || !number || !data || !size || number * Screen::Block > length || *size < Screen::Block) return kIOReturnUnsupported;
	memcpy(data, about + (number - 1) * Screen::Block, Screen::Block);
	*size = Screen::Block;
	return kIOReturnSuccess;
}

// The only event that we can tell about without the card's interrupts: something was plugged in or pulled out.
IOReturn HackbookScreen::registerForInterruptType(IOSelect type, IOFBInterruptProc proc, OSObject *target, void *reference, void **interrupt) {
	if (type != kIOFBConnectInterruptType) return kIOReturnUnsupported;
	changedTarget = target, changedReference = reference, changed = proc;
	if (interrupt) *interrupt = &changed;
	return kIOReturnSuccess;
}
IOReturn HackbookScreen::unregisterInterrupt(void *interrupt) {
	if (interrupt != &changed) return kIOReturnBadArgument;
	changed = nullptr;
	return kIOReturnSuccess;
}

void HackbookScreen::plugChanged() {
	stale = true;
	if (auto tell = changed) tell(changedTarget, changedReference);
}
