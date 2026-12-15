#include <windows.h>
#include <setupapi.h>

static const GUID interface_id = {0x79077455, 0x49e2, 0x4352, {0xbd, 0x80, 0x8e, 0x44, 0x3c, 0xc9, 0x41, 0x75}};

unsigned entry(void) {
    for (unsigned i = 0; i < 16384; ++i) {
        HDEVINFO set = SetupDiGetClassDevsW(&interface_id, NULL, NULL, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if (set == INVALID_HANDLE_VALUE)
            return 1;
        SP_DEVICE_INTERFACE_DATA data = {.cbSize = sizeof(data)};
        if (SetupDiEnumDeviceInterfaces(set, NULL, &interface_id, 0, &data) ||
            GetLastError() != ERROR_NO_MORE_ITEMS)
            return 2;
#ifdef BLACK_DETAIL_POLL
        DWORD bytes = 0;
        SP_DEVINFO_DATA dev = {.cbSize = sizeof(dev)};
        if (SetupDiGetDeviceInterfaceDetailW(set, &data, NULL, 0, &bytes, &dev) ||
            GetLastError() != ERROR_INVALID_PARAMETER || bytes)
            return 4;
#endif
        if (!SetupDiDestroyDeviceInfoList(set))
            return 3;
    }
    return 16384;
}
