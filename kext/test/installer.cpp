// The installer of macOS has Apple's display driver for these cards, but not the 3D part. It is often an older macOS than the
// one that it installs. So this asks only: do our changes fit the display driver in there? `kext/test/installer.sh`.
#define main whole
#include "test.cpp"
#undef main

int main(int, char **words) {
	open(words[1]);
	for (uint32_t number : {0x73df, 0x73c3, 0x743f, 0x7422, 0x7424}) {
		char title[60];
		snprintf(title, sizeof(title), "%x in the installer", number);
		story(title, [&] {
			auto before = memory();
			put({number});
			loadOne(Display);
			printf("       display: %s, %zu bytes changed\n", state.kexts[Display], differences(before));
			check(!strcmp(state.kexts[Display], "ready"), "the display driver takes our changes");
			check(chipOfDisplay() == state.chip->revision, "it hears the real chip");
		});
	}
	printf("\n%s\n", faults ? "THERE ARE FAULTS" : "All good.");
	return faults != 0;
}
