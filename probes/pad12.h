#pragma once
#include <xinput.h>

static int read_pad(UINT *events) {
    XINPUT_STATE state;
    DWORD result = XInputGetState(0, &state);
    if (result != ERROR_SUCCESS)
        return result == ERROR_DEVICE_NOT_CONNECTED;
    *events |= 1;
    if (state.Gamepad.wButtons & XINPUT_GAMEPAD_A)
        *events |= 2;
    int x = state.Gamepad.sThumbLX, y = state.Gamepad.sThumbLY;
    if (x < -4096 || x > 4096 || y < -4096 || y > 4096)
        *events |= 4;
    return 1;
}
