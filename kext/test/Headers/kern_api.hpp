// A stand-in for Lilu and the macOS kernel, just large enough for ../../driver.cpp. Only for the test on Linux.
#pragma once
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <map>
#include <string>
#include <vector>
#define EXPORT
#define PRODUCT_NAME HackbookRadeon
#define MODULE_VERSION 0
#define xStringify(a) stringify(a)
#define stringify(a) #a
#define ADDPR(a) HackbookRadeon_##a
#define LOG(text, ...) printf("    log: " text "\n", ##__VA_ARGS__)
#define keepSaid()
#define lilu_os_memcpy memcpy
#define arrsize(a) (sizeof(a) / sizeof(*a))
using mach_vm_address_t = uint64_t;
constexpr int KERN_SUCCESS = 0;

struct IORegistryEntry {
	std::map<std::string, std::string> properties;
	uint32_t number {0}, board {0};
	bool registered {false};
	virtual ~IORegistryEntry() {}
	void setProperty(const char *name, const char *value) { properties[name] = value; }
	void setProperty(const char *name, bool value) { properties[name] = value ? "yes" : "no"; }
	void setProperty(const char *name, uint64_t value, int) { properties[name] = std::to_string(value); }
};
struct IOService : IORegistryEntry {
	virtual bool start(IOService *) { return true; }
	virtual void stop(IOService *) {}
	void registerService() { registered = true; }
};
#define kOSBooleanTrue true
#define OSDynamicCast(type, what) dynamic_cast<type *>(what)
#define OSDeclareDefaultStructors(name)
#define OSDefineMetaClassAndStructors(name, parent)

struct Buffer {
	template <typename T> static T *create(size_t count) { return static_cast<T *>(calloc(count, sizeof(T))); }
	template <typename T> static void deleter(T *what) { free(what); }
};
struct MachInfo { static int setKernelWriting(bool, void *) { return KERN_SUCCESS; } };

extern std::map<std::string, uint64_t> names;
void jump(uint64_t from, const void *to);
struct KernelPatcher {
	enum class Error { NoError, NoSymbolFound };
	static inline void *kernelWriteLock {nullptr};
	struct KextInfo {
		static constexpr size_t Unloaded {0};
		const char *id; const char **paths; size_t count; bool sys[4]; bool user[4]; size_t loadIndex;
		bool off {false};
		void switchOff() { off = true; }
	};
	struct RouteRequest {
		const char *symbol; const void *to;
		template <typename A, typename B> RouteRequest(const char *symbol, A to, B &) : symbol(symbol), to(reinterpret_cast<const void *>(to)) {}
	};
	Error error {Error::NoError};
	std::string hidden;   // a name that this macOS does not have
	Error getError() { return error; }
	void clearError() { error = Error::NoError; }
	uint64_t solveSymbol(size_t, const char *symbol) {
		auto at = names.find(symbol);
		if (at != names.end() && hidden != symbol) return at->second;
		error = Error::NoSymbolFound;
		return 0;
	}
	bool routeMultiple(size_t index, RouteRequest *all, size_t, uint64_t, size_t) {
		auto at = solveSymbol(index, all->symbol);
		if (at) jump(at, all->to);
		return at != 0;
	}
};
struct WIOKit {
	struct VendorID { enum { ATIAMD = 0x1002 }; };
	enum { kIOPCIConfigDeviceID = 2, kIOPCIConfigRevisionID = 8 };
	static uint32_t readPCIConfigValue(IORegistryEntry *card, uint32_t what) { return what == kIOPCIConfigRevisionID ? card->board : card->number; }
};
struct DeviceInfo {
	struct Video { IORegistryEntry *video; uint32_t vendor; };
	std::vector<Video> videoExternal;
	static inline std::vector<Video> cards;
	static DeviceInfo *create() { return new DeviceInfo {cards}; }
	static void deleter(DeviceInfo *info) { delete info; }
};
inline uint32_t trialArgument {0};
inline bool PE_parse_boot_argn(const char *, void *to, int) { if (trialArgument) memcpy(to, &trialArgument, 4); return trialArgument != 0; }
enum class KernelVersion { Sequoia = 24 };
constexpr size_t parseModuleVersion(const char *) { return 0; }
struct BaseDeviceInfo {
	const char *boardIdentifier {"Mac-CFF7D910A743CAAF"};
	static BaseDeviceInfo &get() { static BaseDeviceInfo info; return info; }
};
struct LiluAPI {
	enum { AllowNormal = 1, AllowInstallerRecovery = 2, AllowSafeMode = 4 };
	template <typename T> void onPatcherLoadForce(T) {}
	template <typename A, typename B> void onKextLoadForce(A, size_t, B) {}
};
inline LiluAPI lilu;
struct PluginConfiguration {
	const char *product; size_t version; uint32_t runmode;
	const char **off; size_t offs; const char **debug; size_t debugs; const char **beta; size_t betas;
	KernelVersion from, to; void (*start)();
};

// Parts of the kernel that only the trial in a running macOS uses.
using thread_t = void *; using wait_result_t = int; using OSReturn = int;
inline void IOSleep(unsigned) {}
static constexpr unsigned kOSKextReturnDeferred = 0xdc008011;
inline OSReturn OSKextLoadKextWithIdentifier(const char *) { return 0; }
inline thread_t current_thread() { return nullptr; }
inline void thread_terminate(thread_t) {}
inline void thread_deallocate(thread_t) {}
inline int kernel_thread_start(void (*)(void *, wait_result_t), void *, thread_t *) { return 1; }
