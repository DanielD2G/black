// Two frames in flight. Every frame overwrites the same default resources,
// and one persistently mapped readback buffer keeps a slot for each allocator.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { SIDE = 64, PITCH = 256, IMAGE = SIDE * PITCH, WORDS = 16384, BYTES = WORDS * 4,
       SLOT = BYTES + IMAGE, SLOTS = 2, FRAMES = 60 };

static D3D12_RESOURCE_DESC buffer(UINT64 bytes) {
    return (D3D12_RESOURCE_DESC){.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
}

static ID3D12Resource *create(ID3D12Device *dev, D3D12_HEAP_TYPE type, D3D12_RESOURCE_DESC desc,
                              D3D12_RESOURCE_STATES state) {
    D3D12_HEAP_PROPERTIES heap = {.Type = type};
    ID3D12Resource *out = NULL;
    return FAILED(ID3D12Device_CreateCommittedResource(dev, &heap, 0, &desc, state, NULL, &IID_ID3D12Resource,
                                                       (void **)&out)) ? NULL : out;
}

static void move(ID3D12GraphicsCommandList *list, ID3D12Resource *r, D3D12_RESOURCE_STATES from,
                 D3D12_RESOURCE_STATES to) {
    D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {r, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, from, to}};
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &b);
}

static UINT word(UINT frame, UINT i) { return frame * 0x9e3779b9u ^ i * 0x01000193u; }

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12Fence *fence, *middle;
    ID3D12DescriptorHeap *rtv;
    ID3D12CommandAllocator *pools[SLOTS][2];
    ID3D12GraphicsCommandList *lists[2];
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&middle)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&rtv)))
        return 1;
    for (UINT i = 0; i < SLOTS * 2; ++i)
        if (FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator,
                                                       (void **)&pools[i / 2][i % 2])))
            return 2;
    for (UINT i = 0; i < 2; ++i)
        if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pools[0][i], NULL,
                                                  &IID_ID3D12GraphicsCommandList, (void **)&lists[i])) ||
            FAILED(ID3D12GraphicsCommandList_Close(lists[i])))
            return 3;
    D3D12_RESOURCE_DESC image = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE, .Height = SIDE,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
    ID3D12Resource *upload = create(dev, D3D12_HEAP_TYPE_UPLOAD, buffer(SLOTS * BYTES), D3D12_RESOURCE_STATE_GENERIC_READ);
    ID3D12Resource *read = create(dev, D3D12_HEAP_TYPE_READBACK, buffer(SLOTS * SLOT), D3D12_RESOURCE_STATE_COPY_DEST);
    ID3D12Resource *shared = create(dev, D3D12_HEAP_TYPE_DEFAULT, buffer(BYTES), D3D12_RESOURCE_STATE_COPY_DEST);
    ID3D12Resource *target = create(dev, D3D12_HEAP_TYPE_DEFAULT, image, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12Resource *temporary[SLOTS] = {0};
    BYTE *in, *out;
    if (!upload || !read || !shared || !target || FAILED(ID3D12Resource_Map(upload, 0, NULL, (void **)&in)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, (void **)&out)))
        return 4;
    D3D12_CPU_DESCRIPTOR_HANDLE view = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rtv);
    ID3D12Device_CreateRenderTargetView(dev, target, NULL, view);

    for (UINT frame = 0; frame < FRAMES + SLOTS; ++frame) {
        UINT slot = frame % SLOTS;
        if (frame >= SLOTS) {
            UINT old = frame - SLOTS;
            // Poll on even frames, block on odd ones.
            if (frame & 1 && FAILED(ID3D12Fence_SetEventOnCompletion(fence, old + 1, NULL)))
                return 5;
            while (ID3D12Fence_GetCompletedValue(fence) < old + 1)
                ;
            if (ID3D12Fence_GetCompletedValue(middle) < old + 1)
                return 6;
            const UINT *words = (const UINT *)(out + slot * SLOT);
            for (UINT i = 0; i < WORDS; ++i)
                if (words[i] != word(old, i))
                    return 0xbad0000000 | (UINT64)old << 16 | i;
            for (UINT y = 0; y < SIDE; ++y)
                for (UINT x = 0; x < SIDE; ++x)
                    if (words[WORDS + y * PITCH / 4 + x] != (0xff000000 | (old & 1 ? 0xff : 0) | (old & 2 ? 0xff00 : 0)))
                        return 0xbac0000000 | (UINT64)old << 16 | (y << 8) | x;
            if (ID3D12Resource_Release(temporary[slot]))
                return 7;
            for (UINT i = 0; i < 2; ++i)
                if (FAILED(ID3D12CommandAllocator_Reset(pools[slot][i])))
                    return 8;
        }
        if (frame >= FRAMES)
            continue;
        temporary[slot] = create(dev, D3D12_HEAP_TYPE_DEFAULT, buffer(BYTES), D3D12_RESOURCE_STATE_COPY_DEST);
        if (!temporary[slot])
            return 9;
        for (UINT i = 0; i < WORDS; ++i)
            ((UINT *)(in + slot * BYTES))[i] = word(frame, i);
        for (UINT i = 0; i < 2; ++i)
            if (FAILED(ID3D12GraphicsCommandList_Reset(lists[i], pools[slot][i], NULL)))
                return 10;
        ID3D12GraphicsCommandList *l = lists[0];
        float color[4] = {frame & 1 ? 1.f : 0.f, frame & 2 ? 1.f : 0.f, 0.f, 1.f};
        ID3D12GraphicsCommandList_ClearRenderTargetView(l, view, color, 0, NULL);
        ID3D12GraphicsCommandList_CopyBufferRegion(l, shared, 0, upload, slot * BYTES, BYTES);
        move(l, shared, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyBufferRegion(l, temporary[slot], 0, shared, 0, BYTES);
        l = lists[1];
        move(l, temporary[slot], D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyBufferRegion(l, read, slot * SLOT, temporary[slot], 0, BYTES);
        move(l, shared, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COPY_DEST);
        move(l, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
        D3D12_TEXTURE_COPY_LOCATION src = {.pResource = target, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
        D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = read, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {slot * SLOT + BYTES, {image.Format, SIDE, SIDE, 1, PITCH}}};
        ID3D12GraphicsCommandList_CopyTextureRegion(l, &dst, 0, 0, 0, &src, NULL);
        move(l, target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_RENDER_TARGET);
        for (UINT i = 0; i < 2; ++i) {
            if (FAILED(ID3D12GraphicsCommandList_Close(lists[i])))
                return 11;
            ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList **)&lists[i]);
            if (FAILED(ID3D12CommandQueue_Signal(queue, i ? fence : middle, frame + 1)))
                return 12;
        }
        // A poll in the middle of the frame may submit what is open.
        if (frame % 5 == 0)
            ID3D12Fence_GetCompletedValue(fence);
    }
    return 0xf1200000 | FRAMES;
}
