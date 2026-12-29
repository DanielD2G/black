// Exercise the GNU personality, its cleanup landing pad and its second pass.
static int alive;

struct Guard {
    Guard() { ++alive; }
    ~Guard() { --alive; }
};

__attribute__((noinline)) static void raise_it() {
    Guard guard;
    throw 42;
}

extern "C" int entry() {
    try {
        raise_it();
    } catch (int n) {
        return alive == 0 ? n : 1;
    }
    return 2;
}

// No CRT startup or static teardown in this freestanding probe.
extern "C" int atexit(void (*)()) { return 0; }
