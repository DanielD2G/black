#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

static ID3D12Fence *a, *b;
static ID3D12CommandQueue *queue;
static HANDLE advance;
static const UINT64 first = 0x100000003ULL;

static int next_phase(void) {
    if (WaitForSingleObject(advance, 5000) != WAIT_OBJECT_0)
        return 0;
    SwitchToThread();
    return 1;
}

static DWORD WINAPI signal_later(void *unused) {
    (void)unused;
    if (!next_phase() || ID3D12Fence_Signal(a, first - 1))
        return 1;
    SwitchToThread();
    if (ID3D12Fence_Signal(a, first))
        return 2;
    if (!next_phase() || ID3D12CommandQueue_Signal(queue, b, 7))
        return 3;
    SwitchToThread();
    if (ID3D12Fence_Signal(a, first + 2))
        return 4;
    if (!next_phase() || ID3D12CommandQueue_Signal(queue, b, 11))
        return 5;
    return 0;
}

uint64_t entry(void) {
    ID3D12Device1 *dev = NULL;
    D3D12_COMMAND_QUEUE_DESC desc = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device1, (void **)&dev) || !dev)
        return 1;
    if (ID3D12Device1_CreateCommandQueue(dev, &desc, &IID_ID3D12CommandQueue, (void **)&queue) ||
        ID3D12Device1_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&a) ||
        ID3D12Device1_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&b))
        return 2;
    advance = CreateEventW(NULL, FALSE, FALSE, NULL);
    if (!advance)
        return 3;
    HANDLE worker = CreateThread(NULL, 0, signal_later, NULL, 0, NULL);
    if (!worker)
        return 4;
    ID3D12Fence *fences[] = {a, b, a};
    UINT64 values[] = {first, 7, first + 2};
    if (!SetEvent(advance) ||
        ID3D12Device1_SetEventOnMultipleFenceCompletion(dev, fences, values, 3,
            D3D12_MULTIPLE_FENCE_WAIT_FLAG_ANY, NULL) ||
        ID3D12Fence_GetCompletedValue(a) != first || ID3D12Fence_GetCompletedValue(b) != 0)
        return 5;
    if (!SetEvent(advance) ||
        ID3D12Device1_SetEventOnMultipleFenceCompletion(dev, fences, values, 3,
            D3D12_MULTIPLE_FENCE_WAIT_FLAG_ALL, NULL) ||
        ID3D12Fence_GetCompletedValue(a) != first + 2 || ID3D12Fence_GetCompletedValue(b) != 7)
        return 6;
    if (ID3D12Device1_SetEventOnMultipleFenceCompletion(dev, fences, values, 3,
            D3D12_MULTIPLE_FENCE_WAIT_FLAG_ALL, NULL))
        return 7;
    if (!SetEvent(advance) || ID3D12Fence_SetEventOnCompletion(b, 11, NULL) ||
        ID3D12Fence_GetCompletedValue(b) != 11)
        return 8;
    DWORD exit_code;
    if (WaitForSingleObject(worker, 5000) != WAIT_OBJECT_0 ||
        !GetExitCodeThread(worker, &exit_code) || exit_code)
        return 9;
    if (!CloseHandle(worker) || !CloseHandle(advance) || ID3D12Fence_Release(a) ||
        ID3D12Fence_Release(b) || ID3D12CommandQueue_Release(queue) || ID3D12Device1_Release(dev))
        return 10;
    return 0x464e4345;
}
