// Connects our screens (screen.cpp) with IOGraphicsFamily, Apple's screen part, while macOS runs.
// Since macOS 11 that part is in a second package, which is loaded after the drivers that OpenCore adds. So nothing of ours can be linked
// against it. Instead mac/build.sh gives us a placeholder for each of its functions, and here they are filled in as soon as Lilu says that
// the part is there. The class of a screen gets a table of functions made of two: Apple's own, and ours in the places that we answer ourselves.
#include <Headers/kern_api.hpp>
#include <Headers/kern_util.hpp>
#include <Headers/plugin_start.hpp>
#include <libkern/OSKextLib.h>
#include "driver.hpp"

extern "C" {
	extern void *laterBase[], *laterBegin, *laterEnd;      // Apple's table, constructor and destructor of IOFramebuffer
	extern const uint32_t laterBaseSize;
	extern void laterNever();                              // stands for a function that is never called from here
	extern void *laterScreen[] __asm("__ZTV14HackbookScreen");
}
extern char ourCode[] __asm("section$start$__TEXT$__text"), ourCodeEnd[] __asm("section$end$__TEXT$__text");

static const char Part[] = "com.apple.iokit.IOGraphicsFamily";
static const char *places[] {"/System/Library/Extensions/IOGraphicsFamily.kext/IOGraphicsFamily", "/System/Library/Extensions/IOGraphicsFamily.kext/Contents/MacOS/IOGraphicsFamily"};
static KernelPatcher::KextInfo part[] {{Part, places, 2, {true}, {}, KernelPatcher::KextInfo::Unloaded}};
static void **merged;
static const OSMetaClass *family;
static volatile bool connected;
static const char *volatile problem;

static const char *connect(KernelPatcher &patcher) {
	auto find = [&](const char *symbol) {
		auto at = patcher.solveSymbol(part[0].loadIndex, symbol);
		if (patcher.getError() == KernelPatcher::Error::NoError && at) return at;
		patcher.clearError();
		return mach_vm_address_t(0);
	};
	auto table = reinterpret_cast<void **>(find("__ZTV13IOFramebuffer"));
	auto last = reinterpret_cast<void *>(find("__ZN13IOFramebuffer24_RESERVEDIOFramebuffer31Ev"));
	auto open = reinterpret_cast<void *>(find("__ZN13IOFramebuffer4openEv"));
	auto final = reinterpret_cast<void *>(find("__ZN13IOFramebuffer24getNotificationSemaphoreEjPP9semaphore"));
	auto begin = reinterpret_cast<void *>(find("__ZN13IOFramebufferC2EPK11OSMetaClass"));
	auto end = reinterpret_cast<void *>(find("__ZN13IOFramebufferD2Ev"));
	auto meta = reinterpret_cast<const OSMetaClass *>(find("__ZN13IOFramebuffer10gMetaClassE"));
	if (!table || !last || !open || !final || !begin || !end || !meta) return "a function of Apple's screen part was not found";
	// Is it built as our description of it says? Otherwise the wrong functions would be called.
	size_t count = HackbookScreen::functions() + 2, place = HackbookScreen::opens() + 2;
	if (count > laterBaseSize) return "Apple's screen part is bigger than expected";
	if (table[place - 1] != last || table[place] != open || table[count - 1] != final) return "Apple's screen part has another order than expected";
	merged = static_cast<void **>(IOMalloc(count * sizeof(void *)));
	if (!merged) return "no memory";
	for (size_t i = 0; i < count; i++) {
		laterBase[i] = table[i];
		auto mine = static_cast<char *>(laterScreen[i]);
		bool ours = mine >= ourCode && mine < ourCodeEnd && mine != reinterpret_cast<char *>(laterNever);
		merged[i] = ours ? laterScreen[i] : table[i];
		if (i >= 2 && !merged[i]) return "Apple's screen part has a hole";
	}
	laterBegin = begin, laterEnd = end, family = meta;
	return nullptr;
}

static void loaded(void *, KernelPatcher &patcher, size_t index, mach_vm_address_t, size_t) {
	if (index != part[0].loadIndex || connected || problem) return;
	if (auto wrong = connect(patcher)) {
		problem = wrong;
		return;
	}
	__sync_synchronize();
	connected = true;
}

bool HackbookScreen::possible(const char *&wrong) {
	wrong = problem;
	if (!connected || wrong) return false;
	auto size = family->getClassSize();          // 0 until that part has started
	if (size && size != sizeof(IOFramebuffer)) wrong = problem = "Apple's screen part has another size than expected";
	return size == sizeof(IOFramebuffer);
}

void HackbookScreen::wake() { OSKextLoadKextWithIdentifier(Part); }

const OSMetaClass *HackbookScreen::kind() { return family; }
void HackbookScreen::dress() { *reinterpret_cast<void ***>(this) = merged + 2; }

// Lilu takes us only before macOS looks for drivers for the cards. This one is there for everybody, and does nothing: it gets us loaded early.
class HackbookRadeon7000Early : public IOService {
	OSDeclareDefaultStructors(HackbookRadeon7000Early)
};
OSDefineMetaClassAndStructors(HackbookRadeon7000Early, IOService)

static const char *off[] {"-radeon7000off"};
static const char *debug[] {"-radeon7000dbg"};
static const char *beta[] {"-radeon7000beta"};

PluginConfiguration ADDPR(config) {
	xStringify(PRODUCT_NAME),
	parseModuleVersion(xStringify(MODULE_VERSION)),
	LiluAPI::AllowNormal | LiluAPI::AllowInstallerRecovery,
	off, arrsize(off),
	debug, arrsize(debug),
	beta, arrsize(beta),
	KernelVersion::HighSierra,
	KernelVersion::Tahoe,
	[]() { lilu.onKextLoadForce(part, 1, loaded); }
};
