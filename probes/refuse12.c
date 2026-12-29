// What a program gets from calls of Direct3D 12 that Black does not carry out. The suite takes from the queue
// its way to wait for a signal that nobody has ordered yet (BLACK_FUTURE12=0). A queue that says that it waits
// has to wait, and one that does not has to say so.
#define COBJMACROS
#define INITGUID
#include <d3d12.h>
#include <stdint.h>

static ID3D12Device *dev;

static UINT waits(void) {
    D3D12_COMMAND_QUEUE_DESC desc = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    ID3D12CommandQueue *queue;
    ID3D12Fence *gate, *behind;
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &desc, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&gate)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&behind)))
        return 2;
    HRESULT told = ID3D12CommandQueue_Wait(queue, gate, 1);
    if (FAILED(ID3D12CommandQueue_Signal(queue, behind, 1)))
        return 3;
    for (UINT i = 0; i < 50 && !ID3D12Fence_GetCompletedValue(behind); ++i)
        Sleep(2);
    if (SUCCEEDED(told) != !ID3D12Fence_GetCompletedValue(behind))
        return 4;
    if (FAILED(ID3D12Fence_Signal(gate, 1)) || FAILED(ID3D12Fence_SetEventOnCompletion(behind, 1, NULL)) ||
        ID3D12Fence_GetCompletedValue(behind) != 1)
        return 5;
    return 0;
}

// A call that returns nothing cannot tell. The program goes on and its next call works.
static UINT silent(void) {
    D3D12_HEAP_PROPERTIES heap = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 256, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    ID3D12Resource *buffer;
    if (FAILED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &desc, D3D12_RESOURCE_STATE_GENERIC_READ, NULL,
                                                    &IID_ID3D12Resource, (void **)&buffer)))
        return 6;
    ID3D12Resource_Unmap(buffer, 0, NULL);
    volatile UINT *words = NULL;
    if (FAILED(ID3D12Resource_Map(buffer, 0, NULL, (void **)&words)) || !words)
        return 7;
    words[63] = 0x12;
    return words[63] != 0x12;
}

uint64_t entry(void) {
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
    UINT error = waits();
    if (!error)
        error = silent();
    return error ? error : 0x4ef05e12;
}
