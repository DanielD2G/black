#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <setupapi.h>
#include <hidsdi.h>
#include <stdint.h>
#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

static BYTE storage[512] __attribute__((aligned(8)));

uint64_t entry(void) {
    GUID guid;
    HidD_GetHidGuid(&guid);
    HDEVINFO set = SetupDiGetClassDevsW(&guid, NULL, NULL, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
    CHECK(set != INVALID_HANDLE_VALUE);
    SP_DEVICE_INTERFACE_DATA iface = {.cbSize = sizeof(iface)};
    SP_DEVINFO_DATA dev = {.cbSize = sizeof(dev)};
    DWORD bytes = 0;
    CHECK(!SetupDiGetDeviceInterfaceDetailW(set, &iface, NULL, 0, &bytes, NULL));
    CHECK(GetLastError() == ERROR_INVALID_PARAMETER && !bytes);
    CHECK(!SetupDiGetDeviceInterfaceDetailA(set, &iface, NULL, 0, &bytes, NULL));
    CHECK(GetLastError() == ERROR_INVALID_PARAMETER && !bytes);
    BYTE report[3] = {0, 42, 99};
    CHECK(!HidD_GetFeature(INVALID_HANDLE_VALUE, report, sizeof(report)) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(!HidD_SetFeature(INVALID_HANDLE_VALUE, report, sizeof(report)) && GetLastError() == ERROR_INVALID_HANDLE);
    if (SetupDiEnumDeviceInterfaces(set, NULL, &guid, 0, &iface)) {
        CHECK(!SetupDiGetDeviceInterfaceDetailW(set, &iface, NULL, 0, &bytes, &dev));
        CHECK(GetLastError() == ERROR_INSUFFICIENT_BUFFER && bytes > 8 && bytes <= sizeof(storage));
        PSP_DEVICE_INTERFACE_DETAIL_DATA_W detail = (void *)storage;
        detail->cbSize = sizeof(*detail);
        CHECK(!SetupDiGetDeviceInterfaceDetailW(set, &iface, detail, bytes - 1, NULL, NULL));
        CHECK(GetLastError() == ERROR_INSUFFICIENT_BUFFER);
        CHECK(SetupDiGetDeviceInterfaceDetailW(set, &iface, detail, bytes, NULL, NULL));
        HANDLE h = CreateFileW(detail->DevicePath, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE,
                               NULL, OPEN_EXISTING, 0, NULL);
        CHECK(h != INVALID_HANDLE_VALUE);
        HIDD_ATTRIBUTES attr = {.Size = sizeof(attr)};
        CHECK(HidD_GetAttributes(h, &attr) && attr.VendorID == 0x045e && attr.ProductID == 0x028e);
        CHECK(!HidD_GetFeature(h, report, sizeof(report)) && GetLastError() == ERROR_NOT_SUPPORTED);
        CHECK(!HidD_SetFeature(h, report, sizeof(report)) && GetLastError() == ERROR_NOT_SUPPORTED);
        CHECK(report[0] == 0 && report[1] == 42 && report[2] == 99);
        CHECK(CloseHandle(h));
        CHECK(SetupDiEnumDeviceInterfaces(set, &dev, &guid, 0, &iface));
        PSP_DEVICE_INTERFACE_DETAIL_DATA_A narrow = (void *)storage;
        narrow->cbSize = sizeof(*narrow);
        DWORD cb = 0;
        CHECK(SetupDiGetDeviceInterfaceDetailA(set, &iface, narrow, sizeof(storage), &cb, NULL));
        CHECK(cb * 2 - 4 == bytes && narrow->DevicePath[0] == '\\');
    } else CHECK(GetLastError() == ERROR_NO_MORE_ITEMS);
    CHECK(SetupDiDestroyDeviceInfoList(set));
    CHECK(!SetupDiGetDeviceInterfaceDetailW(set, &iface, NULL, 0, &bytes, NULL));
    CHECK(GetLastError() == ERROR_INVALID_HANDLE);
    return 0x617704;
}
