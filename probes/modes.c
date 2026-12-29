#define INITGUID
#define COBJMACROS
#include <dxgi1_2.h>
#include <windows.h>
#include <stdint.h>

// With BLACK_MODE_LIST=1, user32 and DXGI offer the same modes and end in the
// current one, which stays the choice of a program that has no preference.
uint64_t entry(void) {
    DEVMODEW now = {.dmSize = sizeof(now)}, mode = {.dmSize = sizeof(mode)};
    IDXGIFactory1 *factory;
    IDXGIAdapter1 *adapter;
    IDXGIOutput *output;
    IDXGIOutput1 *modern;
    static DXGI_MODE_DESC list[32];
    static DXGI_MODE_DESC1 list1[32];
    const DXGI_FORMAT format = DXGI_FORMAT_R8G8B8A8_UNORM;
    UINT count = 0, count1 = 32, hd = 0;
    if (!EnumDisplaySettingsW(NULL, ENUM_CURRENT_SETTINGS, &now) || now.dmPelsWidth != 1920 || now.dmPelsHeight != 1080)
        return 1;
    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_EnumAdapters1(factory, 0, &adapter)) ||
        FAILED(IDXGIAdapter1_EnumOutputs(adapter, 0, &output)) ||
        FAILED(IDXGIOutput_QueryInterface(output, &IID_IDXGIOutput1, (void **)&modern)) ||
        FAILED(IDXGIOutput_GetDisplayModeList(output, format, 0, &count, NULL)) || count < 5 || count > 32)
        return 2;
    UINT few = count - 1;
    if (IDXGIOutput_GetDisplayModeList(output, format, 0, &few, list) != DXGI_ERROR_MORE_DATA ||
        FAILED(IDXGIOutput_GetDisplayModeList(output, format, 0, &count, list)) ||
        FAILED(IDXGIOutput1_GetDisplayModeList1(modern, format, 0, &count1, list1)) || count1 != count)
        return 3;
    for (UINT i = 0; i < count; ++i) {
        if (!EnumDisplaySettingsW(NULL, i, &mode) || mode.dmPelsWidth != list[i].Width || mode.dmPelsHeight != list[i].Height ||
            mode.dmDisplayFrequency != now.dmDisplayFrequency || list1[i].Width != list[i].Width ||
            list1[i].Height != list[i].Height || list1[i].Format != format || list1[i].Stereo ||
            list[i].RefreshRate.Numerator != now.dmDisplayFrequency || list[i].RefreshRate.Denominator != 1)
            return 0x100 + i;
        if (list[i].Width > now.dmPelsWidth || list[i].Height > now.dmPelsHeight)
            return 0x200 + i;
        hd |= list[i].Width == 1280 && list[i].Height == 720;
    }
    if (!hd || EnumDisplaySettingsW(NULL, count, &mode) || list[count - 1].Width != 1920 || list[count - 1].Height != 1080)
        return 4;
    DXGI_MODE_DESC want = {.Width = 1270, .Height = 730, .Format = format}, any = {.Format = format}, got;
    if (FAILED(IDXGIOutput_FindClosestMatchingMode(output, &want, &got, NULL)) || got.Width != 1280 || got.Height != 720)
        return 5;
    if (FAILED(IDXGIOutput_FindClosestMatchingMode(output, &any, &got, NULL)) || got.Width != 1920 || got.Height != 1080)
        return 6;
    // The display itself only runs at its own.
    if (ChangeDisplaySettingsExW(NULL, &now, NULL, CDS_TEST | CDS_FULLSCREEN, NULL) != DISP_CHANGE_SUCCESSFUL)
        return 7;
    EnumDisplaySettingsW(NULL, 0, &mode);
    if (ChangeDisplaySettingsExW(NULL, &mode, NULL, CDS_TEST, NULL) != DISP_CHANGE_BADMODE)
        return 8;
    return 0x30de5;
}
