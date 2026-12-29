#define INITGUID
#define COBJMACROS
#include <dxgi1_6.h>
#include <setupapi.h>
#include <stdint.h>

_Static_assert(sizeof(SP_DEVINFO_DATA) == 32, "Win64 SP_DEVINFO_DATA ABI");

static WCHAR *append(WCHAR *out, const WCHAR *text) {
    while (*text)
        *out++ = *text++;
    *out = 0;
    return out;
}

static WCHAR *hex(WCHAR *out, DWORD n, unsigned min) {
    unsigned digits = 8;
    while (digits > min && !(n >> ((digits - 1) * 4)))
        --digits;
    while (digits)
        *out++ = L"0123456789ABCDEF"[(n >> (--digits * 4)) & 15];
    *out = 0;
    return out;
}

static BOOL same(const WCHAR *s, const WCHAR *t) {
    while (*s && *s == *t) {
        ++s;
        ++t;
    }
    return *s == *t;
}

uint64_t entry(void) {
    IDXGIFactory *factory;
    IDXGIAdapter *adapter;
    DXGI_ADAPTER_DESC desc;
    if (FAILED(CreateDXGIFactory(&IID_IDXGIFactory, (void **)&factory)))
        return 1;
    if (FAILED(IDXGIFactory_EnumAdapters(factory, 0, &adapter)) ||
        FAILED(IDXGIAdapter_GetDesc(adapter, &desc)))
        return 2;
    IDXGIAdapter_Release(adapter);
    IDXGIFactory_Release(factory);

    HDEVINFO set = SetupDiGetClassDevsW(NULL, L"PCI", NULL, DIGCF_ALLCLASSES);
    SP_DEVINFO_DATA data;
    data.cbSize = sizeof(data);
    if (set == INVALID_HANDLE_VALUE || !SetupDiEnumDeviceInfo(set, 0, &data))
        return 3;
    DWORD n = 0, type = 0;
    WCHAR buf[260], id[128], path[340];
    if (!SetupDiGetDeviceRegistryPropertyW(set, &data, SPDRP_CLASS, &type, (BYTE *)buf, sizeof(buf), &n) ||
        type != REG_SZ || !same(buf, L"Display"))
        return 4;
    WCHAR *p = hex(append(id, L"PCI\\VEN_"), desc.VendorId, 4);
    p = hex(append(p, L"&DEV_"), desc.DeviceId, 4);
    p = hex(append(p, L"&SUBSYS_"), desc.SubSysId, 8);
    p = hex(append(p, L"&REV_"), desc.Revision, 2);
    if (SetupDiGetDeviceRegistryPropertyW(set, &data, SPDRP_HARDWAREID, &type, NULL, 0, &n) ||
        GetLastError() != ERROR_INSUFFICIENT_BUFFER || n != (p - id + 2) * sizeof(WCHAR))
        return 5;
    if (!SetupDiGetDeviceRegistryPropertyW(set, &data, SPDRP_HARDWAREID, &type, (BYTE *)buf, n, NULL) ||
        type != REG_MULTI_SZ || !same(buf, id) || buf[n / sizeof(WCHAR) - 1] != 0)
        return 6;
    if (!SetupDiGetDeviceRegistryPropertyW(set, &data, SPDRP_DRIVER, &type, (BYTE *)buf, sizeof(buf), &n) ||
        type != REG_SZ || !*buf)
        return 7;
    append(append(path, L"SYSTEM\\CurrentControlSet\\Control\\Class\\"), buf);
    if (!SetupDiGetDeviceRegistryPropertyW(set, &data, SPDRP_DEVICEDESC, &type, (BYTE *)buf, sizeof(buf), &n) ||
        type != REG_SZ || !*buf)
        return 8;
    if (SetupDiGetDeviceInstanceIdW(set, &data, NULL, 0, &n) ||
        GetLastError() != ERROR_INSUFFICIENT_BUFFER || n > 260 ||
        !SetupDiGetDeviceInstanceIdW(set, &data, buf, n, NULL) || !*buf || buf[n - 1])
        return 9;
    if (!SetupDiDestroyDeviceInfoList(set))
        return 10;
    HKEY key;
    if (RegOpenKeyExW(HKEY_LOCAL_MACHINE, path, 0, KEY_READ, &key) != ERROR_SUCCESS)
        return 11;
    n = sizeof(buf);
    if (RegQueryValueExW(key, L"DriverVersion", NULL, &type, (BYTE *)buf, &n) != ERROR_SUCCESS ||
        type != REG_SZ || !*buf || n > sizeof(buf) || n < 2 || buf[n / sizeof(WCHAR) - 1])
        return 12;
    if (RegCloseKey(key) != ERROR_SUCCESS)
        return 13;
    return 0x504349;
}
