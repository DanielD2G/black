// Synthetic traffic from per-frame import rates. All effects are local
// to the guest. Probe missing preferences without creating registry keys.
#include <setjmp.h>
#include <xinput.h>

extern float mix_floor(float);
extern float mix_cos(float);
extern void mix_enter(CRITICAL_SECTION *);
extern void mix_wake(CONDITION_VARIABLE *);
extern void mix_fill(void *, int, size_t);
extern void mix_leave(CRITICAL_SECTION *);
extern unsigned mix_checksum(unsigned, unsigned);
__declspec(dllimport) int __attribute__((returns_twice)) __intrinsic_setjmp(jmp_buf, void *);

static void fill_records(unsigned frame, unsigned count) {
    unsigned char record[64];
    for (unsigned i = 0; i < count; ++i) {
        unsigned char tag = frame + i;
        EnterCriticalSection(&mixer);
        mix_fill(record, tag, sizeof(record));
        mix_leave(&mixer);
        if (record[0] != tag || record[63] != tag) ExitProcess(49);
    }
}

static void checkpoint(int restore) {
    jmp_buf env;
    int result = __intrinsic_setjmp(env, NULL);
    if (restore && !result) longjmp(env, 7);
    if (result != (restore ? 7 : 0)) ExitProcess(50);
}

static void poll_inputs(unsigned frame) {
    MSG msg;
    PeekMessageA(&msg, NULL, 0, 0, PM_NOREMOVE);
    for (unsigned i = 0; i < 2; ++i) {
        float x = mix_floor((float)(frame + i) + 0.5f);
        mix_enter(&mixer);
        if (x != (float)(frame + i)) ExitProcess(56);
        LeaveCriticalSection(&mixer);
        HKEY key = NULL;
        if (RegOpenKeyExA(HKEY_CURRENT_USER, "Software\\Black\\Frame11\\Controls", 0,
                          KEY_READ, &key) != ERROR_FILE_NOT_FOUND || key ||
            RegOpenKeyExA(HKEY_CURRENT_USER, "Software\\Black\\Frame11\\Audio", 0,
                          KEY_READ, &key) != ERROR_FILE_NOT_FOUND || key) ExitProcess(51);
        XINPUT_STATE state;
        XINPUT_BATTERY_INFORMATION battery;
        DWORD status = XInputGetState(i, &state);
        if (status != ERROR_SUCCESS && status != ERROR_DEVICE_NOT_CONNECTED) ExitProcess(52);
        status = XInputGetBatteryInformation(i, BATTERY_DEVTYPE_GAMEPAD, &battery);
        if (status != ERROR_SUCCESS && status != ERROR_DEVICE_NOT_CONNECTED) ExitProcess(53);
        SetCursor(NULL);
    }
    for (unsigned i = 0; i < 3 + (frame & 1); ++i) checkpoint(i == 0);
    fill_records(frame, 2);
}

static void prepare_materials(unsigned frame) {
    const char *names[] = {"tile:opaque", "tile:alpha", "tile:overlay"};
    for (unsigned i = 0; i < 3; ++i)
        if (strstr(names[i], ":") != names[i] + 4) ExitProcess(54);
    fill_records(frame, 27);
}
