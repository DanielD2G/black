#include <windows.h>
#include <xinput.h>
#include <stdint.h>

typedef DWORD(WINAPI *GetStateEx)(DWORD, XINPUT_STATE *);
_Static_assert(sizeof(XINPUT_STATE) == 16 && sizeof(XINPUT_CAPABILITIES) == 20, "XInput ABI");

uint64_t entry(void) {
    HMODULE dll = GetModuleHandleA("xinput1_4.dll");
    if (!dll)
        return 1;
    GetStateEx extended = (GetStateEx)(uintptr_t)GetProcAddress(dll, MAKEINTRESOURCEA(100));
    if (!extended)
        return 2;
    XINPUT_STATE state, neutral, repeated;
    XINPUT_CAPABILITIES caps;
    XINPUT_VIBRATION stop = {0, 0};
    if (XInputGetState(XUSER_MAX_COUNT, &state) != ERROR_BAD_ARGUMENTS ||
        XInputGetState(0, NULL) != ERROR_BAD_ARGUMENTS)
        return 3;
    DWORD status = XInputGetState(0, &state);
    if (status == ERROR_DEVICE_NOT_CONNECTED) {
        if (extended(0, &state) != status ||
            XInputGetCapabilities(0, XINPUT_FLAG_GAMEPAD, &caps) != status ||
            XInputSetState(0, &stop) != status)
            return 4;
        return 0x58490000;
    }
    if (status || extended(0, &repeated) || XInputGetCapabilities(0, 0, &caps) ||
        caps.Type != XINPUT_DEVTYPE_GAMEPAD || caps.SubType != XINPUT_DEVSUBTYPE_GAMEPAD)
        return 5;
    XInputEnable(FALSE);
    DWORD first = XInputGetState(0, &neutral);
    DWORD second = extended(0, &repeated);
    XInputEnable(TRUE);
    if (first || second || neutral.dwPacketNumber != repeated.dwPacketNumber ||
        neutral.Gamepad.wButtons || neutral.Gamepad.bLeftTrigger || neutral.Gamepad.bRightTrigger ||
        neutral.Gamepad.sThumbLX || neutral.Gamepad.sThumbLY ||
        neutral.Gamepad.sThumbRX || neutral.Gamepad.sThumbRY)
        return 6;
    status = XInputSetState(0, &stop);
    if (status != ERROR_SUCCESS && status != ERROR_NOT_SUPPORTED)
        return 7;
    return 0x584a0000 | state.Gamepad.wButtons;
}
