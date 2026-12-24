// The `main` of a leak-checked program: it calls the program's own, which `cc-leaks` renames,
// and then wipes the stack that used. `leaks` counts whatever a word of memory points at as
// still in use, so without this a pointer left in a dead frame hides what was never freed.

#include <stddef.h>

int gruv_program_main(void);

// its frame has to start where the frames of the program did, so it is never inlined
[[gnu::noinline]] static void wipe_stack(void) {
    // volatile, so the writes are not removed as dead
    volatile unsigned char used[1 << 16];
    for (size_t i = 0; i < sizeof used; ++i) {
        used[i] = 0;
    }
}

int main(void) {
    int status = gruv_program_main();
    wipe_stack();
    return status;
}
