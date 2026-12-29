#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stddef.h>
#include <stdint.h>

_Static_assert(offsetof(ID3D12Device5Vtbl, CreateCommandList1) == 51 * 8 &&
                   offsetof(ID3D12Device5Vtbl, GetResourceAllocationInfo1) == 56 * 8 &&
                   offsetof(ID3D12Device5Vtbl, EnumerateMetaCommands) == 59 * 8 &&
                   sizeof(D3D12_RESOURCE_ALLOCATION_INFO1) == 24,
               "ID3D12Device5 Win64 ABI");
_Static_assert(offsetof(ID3D12GraphicsCommandList4Vtbl, SetSamplePositions) == 63 * 8 &&
                   offsetof(ID3D12GraphicsCommandList4Vtbl, SetViewInstanceMask) == 65 * 8 &&
                   offsetof(ID3D12GraphicsCommandList4Vtbl, SetProtectedResourceSession) == 67 * 8,
               "ID3D12GraphicsCommandList4 Win64 ABI");

static int group_events(ID3D12Device5 *dev) {
    ID3D12Fence *f[2] = {0};
    UINT64 values[] = {3, 7};
    HANDLE any = CreateEventW(NULL, FALSE, FALSE, NULL);
    HANDLE all = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!any || !all)
        return 0;
    for (UINT i = 0; i < 2; ++i)
        if (ID3D12Device5_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&f[i]) != S_OK)
            return 0;
    if (ID3D12Device5_SetEventOnMultipleFenceCompletion(dev, f, values, 2,
                D3D12_MULTIPLE_FENCE_WAIT_FLAG_ANY, any) != S_OK ||
        ID3D12Device5_SetEventOnMultipleFenceCompletion(dev, f, values, 2,
                D3D12_MULTIPLE_FENCE_WAIT_FLAG_ALL, all) != S_OK ||
        ID3D12Fence_Signal(f[0], 2) || WaitForSingleObject(any, 0) != WAIT_TIMEOUT ||
        ID3D12Fence_Signal(f[1], 7) || WaitForSingleObject(any, 0) != WAIT_OBJECT_0 ||
        WaitForSingleObject(all, 0) != WAIT_TIMEOUT || ID3D12Fence_Signal(f[0], 3) ||
        WaitForSingleObject(any, 0) != WAIT_TIMEOUT || WaitForSingleObject(all, 0) != WAIT_OBJECT_0 ||
        ID3D12Device5_SetEventOnMultipleFenceCompletion(dev, f, values, 2, 0, all) != S_OK ||
        WaitForSingleObject(all, 0) != WAIT_OBJECT_0)
        return 0;
    return !ID3D12Fence_Release(f[0]) && !ID3D12Fence_Release(f[1]) && CloseHandle(any) && CloseHandle(all);
}

static int allocation(ID3D12Device5 *dev) {
    D3D12_RESOURCE_DESC buffer = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 65537,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    D3D12_FEATURE_DATA_D3D12_OPTIONS3 opts = {0};
    if (ID3D12Device5_CheckFeatureSupport(dev, D3D12_FEATURE_D3D12_OPTIONS3, &opts, sizeof(opts)) ||
        !(opts.WriteBufferImmediateSupportFlags & D3D12_COMMAND_LIST_SUPPORT_FLAG_DIRECT))
        return 0;
    D3D12_HEAP_DESC desc = {
        .SizeInBytes = 131072,
        .Properties = {.Type = D3D12_HEAP_TYPE_DEFAULT, .CreationNodeMask = 1, .VisibleNodeMask = 1},
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_BUFFERS};
    ID3D12Heap *heap = NULL;
    ID3D12Resource *res = NULL;
    if (ID3D12Device5_CreateHeap1(dev, &desc, NULL, &IID_ID3D12Heap, (void **)&heap) ||
        !heap || ID3D12Heap_Release(heap) ||
        ID3D12Device5_CreateCommittedResource1(dev, &desc.Properties, D3D12_HEAP_FLAG_NONE,
            &buffer, D3D12_RESOURCE_STATE_COPY_DEST, NULL, NULL, &IID_ID3D12Resource, (void **)&res) ||
        !res || ID3D12Resource_Release(res))
        return 0;
    D3D12_RESOURCE_ALLOCATION_INFO1 details[2] = {{UINT64_MAX, 0, 0}, {1, 2, 3}};
    D3D12_RESOURCE_ALLOCATION_INFO total = ID3D12Device5_GetResourceAllocationInfo1(dev, 0, 1, &buffer, details);
    if (total.SizeInBytes != 131072 || total.Alignment != 65536 || details[0].Offset ||
        details[0].SizeInBytes != total.SizeInBytes || details[0].Alignment != total.Alignment ||
        details[1].Offset != 1 || details[1].Alignment != 2 || details[1].SizeInBytes != 3)
        return 0;
    D3D12_RESOURCE_ALLOCATION_INFO size = ID3D12Device5_GetResourceAllocationInfo1(dev, 0, 1, &buffer, NULL);
    return size.SizeInBytes == total.SizeInBytes && size.Alignment == total.Alignment;
}

static int list_interfaces(ID3D12GraphicsCommandList *list, D3D12_COMMAND_LIST_TYPE type) {
    static const IID *const ids[] = {&IID_ID3D12GraphicsCommandList1, &IID_ID3D12GraphicsCommandList2,
                                     &IID_ID3D12GraphicsCommandList3, &IID_ID3D12GraphicsCommandList4};
    IUnknown *identity = NULL;
    if (ID3D12GraphicsCommandList_QueryInterface(list, &IID_IUnknown, (void **)&identity) != S_OK || !identity)
        return 0;
    for (UINT i = 0; i < 4; ++i) {
        IUnknown *version = NULL, *same = NULL;
        if (ID3D12GraphicsCommandList_QueryInterface(list, ids[i], (void **)&version) != S_OK || !version ||
            IUnknown_QueryInterface(version, &IID_IUnknown, (void **)&same) != S_OK || same != identity ||
            IUnknown_Release(same) != 3)
            return 0;
        if (i == 3 && type == D3D12_COMMAND_LIST_TYPE_DIRECT) {
            ID3D12GraphicsCommandList4 *v4 = (ID3D12GraphicsCommandList4 *)version;
            ID3D12GraphicsCommandList4_SetProtectedResourceSession(v4, NULL);
            ID3D12GraphicsCommandList4_SetSamplePositions(v4, 0, 0, NULL);
            ID3D12GraphicsCommandList4_SetViewInstanceMask(v4, 1);
        }
        if (IUnknown_Release(version) != 2)
            return 0;
    }
    return IUnknown_Release(identity) == 1;
}

static UINT command_list(ID3D12Device5 *dev, D3D12_COMMAND_LIST_TYPE type) {
    ID3D12GraphicsCommandList *list = NULL;
    if (ID3D12Device5_CreateCommandList1(dev, 0, type, D3D12_COMMAND_LIST_FLAG_NONE,
                                        &IID_ID3D12GraphicsCommandList, (void **)&list) != S_OK || !list)
        return 1;
    if (ID3D12GraphicsCommandList_GetType(list) != type)
        return 2;
    ID3D12CommandAllocator *pool = NULL;
    if (ID3D12Device5_CreateCommandAllocator(dev, type, &IID_ID3D12CommandAllocator, (void **)&pool) != S_OK ||
        !pool)
        return 3;
    // CreateCommandList1 starts closed, so Reset must work before the first Close.
    if (ID3D12GraphicsCommandList_Reset(list, pool, NULL) != S_OK)
        return 4;
    if (!list_interfaces(list, type))
        return 6;
    if (ID3D12GraphicsCommandList_Close(list) != S_OK ||
        ID3D12GraphicsCommandList_Close(list) != E_FAIL)
        return 4;
    if (ID3D12GraphicsCommandList_Release(list) || ID3D12CommandAllocator_Release(pool))
        return 5;
    return 0;
}

uint64_t entry(void) {
    static const IID *const ids[] = {&IID_ID3D12Device1, &IID_ID3D12Device2, &IID_ID3D12Device3,
                                     &IID_ID3D12Device4, &IID_ID3D12Device5};
    ID3D12Device *base = NULL;
    if (D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&base) != S_OK || !base)
        return 1;
    IUnknown *identity = NULL, *interfaces[5];
    if (ID3D12Device_QueryInterface(base, &IID_IUnknown, (void **)&identity) != S_OK || !identity)
        return 2;
    for (UINT i = 0; i < 5; ++i) {
        if (ID3D12Device_QueryInterface(base, ids[i], (void **)&interfaces[i]) != S_OK || !interfaces[i])
            return 10 + i;
        IUnknown *same = NULL;
        if (IUnknown_QueryInterface(interfaces[i], &IID_IUnknown, (void **)&same) != S_OK || same != identity ||
            IUnknown_Release(same) != 3 + i || IUnknown_AddRef(interfaces[i]) != 4 + i ||
            IUnknown_Release(interfaces[i]) != 3 + i)
            return 20 + i;
    }
    ID3D12Device5 *dev = (ID3D12Device5 *)interfaces[4];
    void *invalid = (void *)(uintptr_t)1;
    if (ID3D12Device5_QueryInterface(dev, &IID_ID3D12Fence, &invalid) != E_NOINTERFACE || invalid ||
        ID3D12Device5_QueryInterface(dev, &IID_IUnknown, NULL) != E_POINTER ||
        IUnknown_Release(identity) != 6)
        return 30;
    UINT count = UINT_MAX;
    if (ID3D12Device5_EnumerateMetaCommands(dev, &count, NULL) != S_OK || count)
        return 31;
    D3D12_META_COMMAND_DESC meta = {.Id.Data1 = 0x12345678};
    count = 1;
    if (ID3D12Device5_EnumerateMetaCommands(dev, &count, &meta) != S_OK || count ||
        meta.Id.Data1 != 0x12345678 || ID3D12Device5_EnumerateMetaCommands(dev, NULL, NULL) != E_INVALIDARG)
        return 32;
    if (!group_events(dev))
        return 34;
    if (!allocation(dev))
        return 33;
    UINT error = command_list(dev, D3D12_COMMAND_LIST_TYPE_DIRECT);
    if (error)
        return 40 + error;
    error = command_list(dev, D3D12_COMMAND_LIST_TYPE_COPY);
    if (error)
        return 50 + error;
    ID3D12GraphicsCommandList4 *v4 = NULL;
    if (ID3D12Device5_CreateCommandList1(dev, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, D3D12_COMMAND_LIST_FLAG_NONE,
                                        &IID_ID3D12GraphicsCommandList4, (void **)&v4) != S_OK || !v4 ||
        ID3D12GraphicsCommandList4_GetType(v4) != D3D12_COMMAND_LIST_TYPE_DIRECT ||
        ID3D12GraphicsCommandList4_Close(v4) != E_FAIL || ID3D12GraphicsCommandList4_Release(v4))
        return 57;
    for (UINT i = 5; i; --i)
        if (IUnknown_Release(interfaces[i - 1]) != i)
            return 60 + i;
    if (ID3D12Device_Release(base))
        return 66;
    return 0xd1250005;
}
