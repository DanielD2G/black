#define INITGUID
#define COBJMACROS
#include <dxgi1_6.h>
#include <d3d11.h>
#include <d3d12.h>
#include <stddef.h>
#include <stdint.h>

_Static_assert(sizeof(DXGI_ADAPTER_DESC) == 304 && sizeof(DXGI_ADAPTER_DESC1) == 312, "adapter ABI");
_Static_assert(sizeof(DXGI_OUTPUT_DESC1) == 152 && sizeof(DXGI_MODE_DESC1) == 32, "SDR ABI");
_Static_assert(offsetof(IDXGIOutput6Vtbl, GetDesc1) == 27 * 8, "output6 slot");
_Static_assert(sizeof(DXGI_OUTPUT_DESC) == 96 && sizeof(DXGI_MODE_DESC) == 28, "display ABI");
_Static_assert(offsetof(IDXGIFactory1Vtbl, EnumAdapters1) == 12 * 8, "factory slot");
_Static_assert(offsetof(IDXGIAdapter1Vtbl, GetDesc1) == 10 * 8, "adapter slot");
_Static_assert(offsetof(IDXGIOutputVtbl, GetDisplayModeList) == 8 * 8, "output slot");

_Static_assert(sizeof(DXGI_ADAPTER_DESC3)==320 && sizeof(DXGI_ADAPTER_DESC2)==320,"adapter4 ABI");
_Static_assert(offsetof(IDXGIAdapter4Vtbl, GetDesc3) == 18 * 8, "adapter4 slot");
_Static_assert(offsetof(IDXGIFactory6Vtbl, EnumAdapterByGpuPreference) == 29 * 8, "factory6 slot");

uint64_t entry(void) {
    IDXGIFactory1 *factory = NULL;
    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        !IDXGIFactory1_IsCurrent(factory))
        return 1;
    IDXGIAdapter1 *adapter;
    if (FAILED(IDXGIFactory1_EnumAdapters1(factory, 0, &adapter)))
        return 2;
    IDXGIAdapter1 *missing = adapter;
    if (IDXGIFactory1_EnumAdapters1(factory, UINT32_MAX, &missing) != DXGI_ERROR_NOT_FOUND || missing)
        return 3;
    void *unknown = adapter;
    if (IDXGIAdapter1_QueryInterface(adapter, &IID_ID3D12Device, &unknown) != E_NOINTERFACE || unknown)
        return 4;
    IDXGIAdapter *base;
    if (FAILED(IDXGIAdapter1_QueryInterface(adapter, &IID_IDXGIAdapter, (void **)&base)))
        return 5;
    DXGI_ADAPTER_DESC1 info;
    DXGI_ADAPTER_DESC original;
    if (FAILED(IDXGIAdapter1_GetDesc1(adapter, &info)) || FAILED(IDXGIAdapter_GetDesc(base, &original)))
        return 6;
    for (unsigned i = 0; i < sizeof(original); ++i)
        if (((const BYTE *)&info)[i] != ((const BYTE *)&original)[i])
            return 7;
    if (!info.Description[0] || !info.VendorId || (info.Flags & DXGI_ADAPTER_FLAG_SOFTWARE) ||
        (!info.DedicatedVideoMemory && !info.SharedSystemMemory))
        return 8;
    MEMORYSTATUSEX ram = {.dwLength = sizeof(ram)};
    if (!GlobalMemoryStatusEx(&ram) || info.SharedSystemMemory > ram.ullTotalPhys / 2)
        return 50;
    IDXGIFactory6 *latest;
    if (FAILED(CreateDXGIFactory2(0,&IID_IDXGIFactory6,(void **)&latest)))
        return 18;
    IDXGIAdapter4 *preferred;
    if (FAILED(IDXGIFactory6_EnumAdapterByGpuPreference(latest,0,DXGI_GPU_PREFERENCE_HIGH_PERFORMANCE,
                                                        &IID_IDXGIAdapter4,(void **)&preferred)))
        return 19;
    DXGI_ADAPTER_DESC3 desc3;
    if (FAILED(IDXGIAdapter4_GetDesc3(preferred,&desc3)) || desc3.VendorId!=info.VendorId ||
        desc3.AdapterLuid.LowPart!=info.AdapterLuid.LowPart) return 20;
    IDXGIAdapter1 *same;
    if (FAILED(IDXGIFactory6_EnumAdapterByLuid(latest,desc3.AdapterLuid,&IID_IDXGIAdapter1,(void **)&same)) ||
        same!=adapter) return 21;
    DXGI_QUERY_VIDEO_MEMORY_INFO memory;
    if (FAILED(IDXGIAdapter4_QueryVideoMemoryInfo(preferred,0,DXGI_MEMORY_SEGMENT_GROUP_LOCAL,&memory)) ||
        !memory.Budget) return 22;
    if (memory.Budget > (info.DedicatedVideoMemory ? info.DedicatedVideoMemory : info.SharedSystemMemory) ||
        memory.AvailableForReservation > memory.Budget) return 51;
    if (!info.DedicatedVideoMemory &&
        (FAILED(IDXGIAdapter4_QueryVideoMemoryInfo(preferred,0,DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL,&memory)) ||
         memory.Budget || memory.CurrentUsage)) return 52;
    BOOL tearing=TRUE;
    if (FAILED(IDXGIFactory6_CheckFeatureSupport(latest,DXGI_FEATURE_PRESENT_ALLOW_TEARING,&tearing,sizeof(tearing))) ||
        tearing) return 23;
    IDXGIAdapter1_Release(same);
    IDXGIAdapter4_Release(preferred);
    IDXGIFactory6_Release(latest);
    LARGE_INTEGER version;
    if (IDXGIAdapter_CheckInterfaceSupport(base, &IID_ID3D11Device, &version) != DXGI_ERROR_UNSUPPORTED)
        return 9;
    IDXGIFactory1_Release(factory);
    if (FAILED(IDXGIAdapter_GetParent(base, &IID_IDXGIFactory1, (void **)&factory)))
        return 10;
    IDXGIOutput *output;
    if (FAILED(IDXGIAdapter_EnumOutputs(base, 0, &output)))
        return 11;
    DXGI_OUTPUT_DESC display;
    if (FAILED(IDXGIOutput_GetDesc(output, &display)) || !display.AttachedToDesktop || !display.Monitor)
        return 12;
    UINT count = 0;
    DXGI_FORMAT format = DXGI_FORMAT_R8G8B8A8_UNORM;
    if (FAILED(IDXGIOutput_GetDisplayModeList(output, format, 0, &count, NULL)) || count != 1)
        return 13;
    DXGI_MODE_DESC mode;
    count = 0;
    if (IDXGIOutput_GetDisplayModeList(output, format, 0, &count, &mode) != DXGI_ERROR_MORE_DATA ||
        count != 1 || FAILED(IDXGIOutput_GetDisplayModeList(output, format, 0, &count, &mode)))
        return 14;
    DEVMODEW current = {.dmSize = sizeof(DEVMODEW)};
    if (!EnumDisplaySettingsW(NULL, ENUM_CURRENT_SETTINGS, &current) ||
        current.dmPelsWidth != mode.Width || current.dmPelsHeight != mode.Height ||
        current.dmDisplayFrequency != mode.RefreshRate.Numerator || mode.RefreshRate.Denominator != 1)
        return 34;
    if (mode.Format != format || mode.Width != (UINT)GetSystemMetrics(SM_CXSCREEN) ||
        mode.Height != (UINT)GetSystemMetrics(SM_CYSCREEN) ||
        mode.Width != (UINT)(display.DesktopCoordinates.right - display.DesktopCoordinates.left) ||
        mode.Height != (UINT)(display.DesktopCoordinates.bottom - display.DesktopCoordinates.top))
        return 15;
    IDXGIOutput6 *extended;
    if (FAILED(IDXGIOutput_QueryInterface(output, &IID_IDXGIOutput6, (void **)&extended)))
        return 24;
    DXGI_OUTPUT_DESC1 desc1;
    if (FAILED(IDXGIOutput6_GetDesc1(extended, &desc1)) || desc1.Monitor != display.Monitor ||
        desc1.ColorSpace != DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709 || desc1.BitsPerColor != 8 ||
        desc1.MaxLuminance != 80.0f || IDXGIOutput6_SupportsOverlays(extended))
        return 25;
    DXGI_MODE_DESC1 srgb;
    format = DXGI_FORMAT_R8G8B8A8_UNORM_SRGB;
    count = 1;
    if (FAILED(IDXGIOutput6_GetDisplayModeList1(extended, format, 0, &count, &srgb)) ||
        count != 1 || srgb.Width != mode.Width || srgb.Format != format || srgb.Stereo ||
        srgb.RefreshRate.Numerator != current.dmDisplayFrequency || srgb.RefreshRate.Denominator != 1)
        return 26;
    IDXGIOutput6_Release(extended);
    ID3D11Device *dev11;
    ID3D11DeviceContext *context;
    if (FAILED(D3D11CreateDevice(base, D3D_DRIVER_TYPE_UNKNOWN, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &dev11, NULL, &context)))
        return 16;
    ID3D12Device *dev12;
    if (FAILED(D3D12CreateDevice((IUnknown *)adapter, D3D_FEATURE_LEVEL_11_0,
                                 &IID_ID3D12Device, (void **)&dev12)) ||
        ID3D12Device_GetNodeCount(dev12) != 1)
        return 17;
    ID3D12Device_Release(dev12);
    ID3D11DeviceContext_Release(context);
    ID3D11Device_Release(dev11);
    IDXGIOutput_Release(output);
    IDXGIAdapter_Release(base);
    IDXGIAdapter1_Release(adapter);
    IDXGIFactory1_Release(factory);
    return 0x44584749;
}
