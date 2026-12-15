#define COBJMACROS
#define WIN32_LEAN_AND_MEAN
#define DIRECTINPUT_VERSION 0x0800
#include <windows.h>
#include <objbase.h>
#include <dinput.h>
#include <stdint.h>

#define CHECK(condition) do { if (!(condition)) return __LINE__; } while (0)

static BOOL CALLBACK enumerate(const DIDEVICEINSTANCEA *info, void *context) {
    unsigned *count = context;
    if (info && info->dwSize == sizeof(*info)) ++*count;
    else *count = 0xffffffff;
    return DIENUM_STOP;
}

uint64_t entry(void) {
    HINSTANCE module = GetModuleHandleW(NULL);
    IDirectInput8A *a;
    IDirectInput8W *w, *other;
    IUnknown *u;
    void *result = (void *)1;
    unsigned count = 0;

    CHECK(module != NULL);
    CHECK(CoCreateInstance(&CLSID_DirectInput8, NULL, CLSCTX_INPROC_SERVER,
                           &IID_IDirectInput8A, &result) == CO_E_NOTINITIALIZED && !result);
    CHECK(CoInitializeEx(NULL, COINIT_MULTITHREADED) == S_OK);
    CHECK(CoCreateInstance(&CLSID_DirectInput8, NULL, CLSCTX_INPROC_SERVER,
                           &IID_IDirectInput8A, NULL) == E_POINTER);
    result = (void *)1;
    CHECK(CoCreateInstance(&CLSID_DirectInput8, NULL, CLSCTX_LOCAL_SERVER,
                           &IID_IDirectInput8W, &result) == REGDB_E_CLASSNOTREG && !result);
    result = (void *)1;
    CHECK(CoCreateInstance(&CLSID_DirectInput8, NULL, CLSCTX_INPROC_SERVER,
                           &IID_IDirectInput7A, &result) == E_NOINTERFACE && !result);
    CHECK(CoCreateInstance(&CLSID_DirectInput8, NULL, CLSCTX_INPROC_SERVER,
                           &IID_IDirectInput8A, (void **)&a) == S_OK && a);
    result = (void *)1;
    CHECK(CoCreateInstance(&CLSID_DirectInput8, (IUnknown *)a, CLSCTX_INPROC_SERVER,
                           &IID_IDirectInput8A, &result) == CLASS_E_NOAGGREGATION && !result);
    CHECK(CoCreateInstance(&CLSID_DirectInput8, NULL, CLSCTX_ALL,
                           &IID_IDirectInput8W, (void **)&other) == S_OK && other);

    result = (void *)1;
    CHECK(IDirectInput8_QueryInterface(a, NULL, &result) == E_POINTER && result == (void *)1);
    CHECK(IDirectInput8_QueryInterface(a, &IID_IUnknown, NULL) == E_POINTER);
    CHECK(IDirectInput8_QueryInterface(a, &IID_IDirectInput7A, &result) == E_NOINTERFACE && !result);
    CHECK(IDirectInput8_QueryInterface(a, &IID_IDirectInput8W, (void **)&w) == S_OK && w && w != other);
    CHECK(IDirectInput8_QueryInterface(a, &IID_IUnknown, (void **)&u) == S_OK && u == (IUnknown *)w);
    CHECK(IUnknown_QueryInterface(u, &IID_IDirectInput8A, &result) == S_OK && result == a);
    CHECK(IDirectInput8_Release(a) == 3);

    IDirectInputDevice8W *device = (void *)1;
    CHECK(IDirectInput8_CreateDevice(w, NULL, &device, NULL) == E_POINTER && !device);
    device = (void *)1;
    CHECK(IDirectInput8_CreateDevice(w, &CLSID_DirectInput8, &device, NULL) == DIERR_NOTINITIALIZED && !device);
    CHECK(IDirectInput8_EnumDevices(a, DI8DEVCLASS_GAMECTRL, NULL, &count, 0) == DIERR_INVALIDPARAM);
    CHECK(IDirectInput8_EnumDevices(a, DI8DEVCLASS_GAMECTRL, enumerate, &count, ~0u) == DIERR_INVALIDPARAM);
    CHECK(IDirectInput8_EnumDevices(a, DI8DEVCLASS_GAMECTRL, enumerate, &count, 0) == DIERR_NOTINITIALIZED && !count);
    CHECK(IDirectInput8_GetDeviceStatus(a, NULL) == E_POINTER);
    CHECK(IDirectInput8_GetDeviceStatus(a, &CLSID_DirectInput8) == DIERR_NOTINITIALIZED);
    CHECK(IDirectInput8_RunControlPanel(w, NULL, 0) == DIERR_NOTINITIALIZED);
    CHECK(IDirectInput8_RunControlPanel(w, NULL, 1) == DIERR_INVALIDPARAM);
    CHECK(IDirectInput8_RunControlPanel(w, (HWND)0xdeadbeef, 1) == E_HANDLE);

    CHECK(IDirectInput8_Initialize(w, NULL, 0x800) == DIERR_INVALIDPARAM);
    CHECK(IDirectInput8_Initialize(w, module, 0) == DIERR_NOTINITIALIZED);
    CHECK(IDirectInput8_Initialize(w, module, 0x7ff) == DIERR_BETADIRECTINPUTVERSION);
    CHECK(IDirectInput8_Initialize(w, module, 0x801) == DIERR_OLDDIRECTINPUTVERSION);
    CHECK(IDirectInput8_GetDeviceStatus(a, &CLSID_DirectInput8) == DIERR_NOTINITIALIZED);
    CHECK(IDirectInput8_Initialize(w, module, 0x800) == DI_OK);
    CHECK(IDirectInput8_Initialize(a, module, 0x800) == DI_OK);
    CHECK(IDirectInput8_Initialize(w, module, 0) == DIERR_NOTINITIALIZED);
    CHECK(IDirectInput8_GetDeviceStatus(a, &CLSID_DirectInput8) == DI_NOTATTACHED);
    CHECK(IDirectInput8_CreateDevice(w, &CLSID_DirectInput8, &device, NULL) == DIERR_DEVICENOTREG && !device);
    CHECK(IDirectInput8_GetDeviceStatus(other, &CLSID_DirectInput8) == DIERR_NOTINITIALIZED);
    CHECK(IDirectInput8_EnumDevices(a, DI8DEVCLASS_GAMECTRL, enumerate, &count, 0) == DI_OK && count <= 1);

    CHECK(IUnknown_Release(u) == 2);
    CHECK(IDirectInput8_Release(a) == 1);
    CHECK(IDirectInput8_Release(w) == 0);
    CHECK(IDirectInput8_Release(other) == 0);
    CHECK(CoCreateInstance(&CLSID_DirectInput8, NULL, CLSCTX_INPROC_SERVER,
                           &IID_IUnknown, (void **)&u) == S_OK && u);
    CHECK(IUnknown_QueryInterface(u, &IID_IDirectInput8W, (void **)&w) == S_OK && u == (IUnknown *)w);
    CHECK(IDirectInput8_Release(w) == 1);
    CHECK(IUnknown_Release(u) == 0);
    CoUninitialize();
    return 0x4449434f;
}
