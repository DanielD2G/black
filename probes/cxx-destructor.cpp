// Both threads are unwinding when the destructors throw and catch again.
#define IN extern "C" __declspec(dllimport)
IN void *CreateThread(void *, unsigned long long, unsigned (*)(void *), void *, unsigned, unsigned *);
IN unsigned WaitForSingleObject(void *, unsigned);
IN int GetExitCodeThread(void *, unsigned *);
IN int CloseHandle(void *);
IN void *CreateEventA(void *, int, int, const char *);
IN int SetEvent(void *);
extern "C" int _fltused = 0;
__asm__(".data\n.globl \"??_7type_info@@6B@\"\n\"??_7type_info@@6B@\": .quad 0\n.text");

static void *ready[2];

__declspec(noinline) static void raise(int value) { throw value; }

struct Cleanup {
    int index;
    int *value;
    ~Cleanup() {
        SetEvent(ready[index]);
        if (WaitForSingleObject(ready[1-index], 10000))
            return;
        try {
            raise(17 - index);
        } catch (int inner) {
            *value = inner;
        }
    }
};

__declspec(noinline) static void start(int index, int *value) {
    Cleanup cleanup{index, value};
    raise(25 + index);
}

static unsigned worker(void *arg) {
    int index = arg != nullptr, result = 0;
    try {
        start(index, &result);
    } catch (int outer) {
        return outer == 25 + index ? outer + result : 1;
    }
    return 2;
}

extern "C" int entry() {
    for (auto &event : ready)
        if (!(event = CreateEventA(nullptr, 1, 0, nullptr)))
            return 3;
    void *thread = CreateThread(nullptr, 0, worker, ready, 0, nullptr);
    unsigned other;
    if (!thread || worker(nullptr) != 42 || WaitForSingleObject(thread, 10000) ||
        !GetExitCodeThread(thread, &other))
        return 4;
    CloseHandle(thread);
    for (auto event : ready)
        CloseHandle(event);
    return other;
}
