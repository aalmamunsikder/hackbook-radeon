// Asks one of Apple's functions of the image: ask <image folder> <symbol> <number ...> -> prints what it returns, and as text if it is text.
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <fstream>
#include <sstream>
#include <string>
#include <sys/mman.h>
#include <unistd.h>
int main(int count, char **words) {
	auto folder = std::string(words[1]);
	auto file = open((folder + "/image.bin").c_str(), O_RDONLY);
	auto length = lseek(file, 0, SEEK_END);
	if (mmap(reinterpret_cast<void *>(0x40000000), length, PROT_READ | PROT_WRITE | PROT_EXEC, MAP_PRIVATE | MAP_FIXED_NOREPLACE, file, 0) == MAP_FAILED) return 2;
	std::ifstream list(folder + "/image.txt");
	uint64_t at {0};
	for (std::string line; std::getline(list, line);) {
		std::istringstream part(line);
		std::string kext, name;
		uint64_t address;
		part >> kext >> std::hex >> address >> name;
		if (name == words[2]) at = address;
	}
	if (!at) return puts("not there"), 1;
	uint64_t a[6] {};
	for (int i = 3; i < count && i < 9; i++) a[i - 3] = strtoull(words[i], nullptr, 0);
	auto answer = reinterpret_cast<uint64_t (*)(uint64_t, uint64_t, uint64_t, uint64_t, uint64_t, uint64_t)>(at)(a[0], a[1], a[2], a[3], a[4], a[5]);
	printf("%s = %lx", words[2], answer);
	if (answer > 0x40000000 && answer < 0x40000000ull + length) printf("  \"%.60s\"", reinterpret_cast<char *>(answer));
	puts("");
}
