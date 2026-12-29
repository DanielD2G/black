// Several threads use one device while its queue still runs. Every submission
// records its next list at once, results are read as soon as their fence says so,
// and other threads create, release, map and move memory in the meantime.
#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

enum { WORDS = 4096, BYTES = WORDS * 4, SLOTS = 3, FRAMES = 240, STEPS = 48 };

static ID3D12Device *dev;
static volatile LONG failed, stopping;

static void fail(LONG code) { InterlockedCompareExchange(&failed, code, 0); }

static ID3D12Resource *buffer(D3D12_HEAP_TYPE type, UINT64 bytes, D3D12_RESOURCE_STATES state) {
    D3D12_HEAP_PROPERTIES heap = {.Type = type};
    D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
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

static UINT word(UINT who, UINT frame, UINT i) { return (who << 28 | frame) * 0x9e3779b9u ^ i * 0x01000193u; }

typedef struct {
    UINT who;
    ID3D12CommandQueue *queue;
    ID3D12Fence *fence;
    ID3D12CommandAllocator *pools[SLOTS];
    ID3D12GraphicsCommandList *list, *again;
    ID3D12CommandAllocator *kept;
    ID3D12Resource *upload, *read, *work, *other;
    UINT *in, *out;
    HANDLE ready, early;
} Stream;

static int open_stream(Stream *s, UINT who) {
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    s->who = who;
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&s->queue)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&s->fence)))
        return 0;
    for (UINT i = 0; i <= SLOTS; ++i)
        if (FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator,
                                                       (void **)(i < SLOTS ? &s->pools[i] : &s->kept))))
            return 0;
    if (FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, s->pools[0], NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&s->list)) ||
        FAILED(ID3D12GraphicsCommandList_Close(s->list)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, s->kept, NULL, &IID_ID3D12GraphicsCommandList,
                                              (void **)&s->again)))
        return 0;
    s->upload = buffer(D3D12_HEAP_TYPE_UPLOAD, SLOTS * BYTES, D3D12_RESOURCE_STATE_GENERIC_READ);
    s->read = buffer(D3D12_HEAP_TYPE_READBACK, 2 * SLOTS * BYTES, D3D12_RESOURCE_STATE_COPY_DEST);
    s->work = buffer(D3D12_HEAP_TYPE_DEFAULT, BYTES, D3D12_RESOURCE_STATE_COMMON);
    s->other = buffer(D3D12_HEAP_TYPE_DEFAULT, BYTES, D3D12_RESOURCE_STATE_COMMON);
    s->ready = CreateEventA(NULL, FALSE, FALSE, NULL);
    s->early = CreateEventA(NULL, FALSE, FALSE, NULL);
    if (!s->upload || !s->read || !s->work || !s->other || !s->ready || !s->early ||
        FAILED(ID3D12Resource_Map(s->upload, 0, NULL, (void **)&s->in)) ||
        FAILED(ID3D12Resource_Map(s->read, 0, NULL, (void **)&s->out)))
        return 0;
    // Submitted every frame without a new recording: it turns the words around
    // through a second buffer, so the frame's own list has to run before it.
    move(s->again, s->work, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE);
    move(s->again, s->other, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST);
    ID3D12GraphicsCommandList_CopyBufferRegion(s->again, s->other, 0, s->work, BYTES / 2, BYTES / 2);
    ID3D12GraphicsCommandList_CopyBufferRegion(s->again, s->other, BYTES / 2, s->work, 0, BYTES / 2);
    move(s->again, s->work, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
    move(s->again, s->other, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COMMON);
    return SUCCEEDED(ID3D12GraphicsCommandList_Close(s->again));
}

static int wait_for(Stream *s, UINT64 value, UINT how) {
    if (how % 3 == 0)
        return SUCCEEDED(ID3D12Fence_SetEventOnCompletion(s->fence, value, NULL));
    if (how % 3 == 1)
        return SUCCEEDED(ID3D12Fence_SetEventOnCompletion(s->fence, value, s->ready)) &&
               WaitForSingleObject(s->ready, 20000) == WAIT_OBJECT_0;
    for (UINT n = 0; ID3D12Fence_GetCompletedValue(s->fence) < value; ++n)
        if (n & 63)
            YieldProcessor();
        else
            Sleep(0);
    return 1;
}

static int check(const Stream *s, UINT frame) {
    const UINT *plain = s->out + frame % SLOTS * 2 * WORDS, *turned = plain + WORDS;
    for (UINT i = 0; i < WORDS; ++i)
        if (plain[i] != word(s->who, frame, i) || turned[i] != word(s->who, frame, i ^ WORDS / 2))
            return 0;
    return 1;
}

static int submit(Stream *s, UINT frame) {
    UINT slot = frame % SLOTS;
    if (frame >= SLOTS && (!wait_for(s, frame - SLOTS + 1, frame) || !check(s, frame - SLOTS)))
        return 0;
    for (UINT i = 0; i < WORDS; ++i)
        s->in[slot * WORDS + i] = word(s->who, frame, i);
    if (FAILED(ID3D12CommandAllocator_Reset(s->pools[slot])) ||
        FAILED(ID3D12GraphicsCommandList_Reset(s->list, s->pools[slot], NULL)))
        return 0;
    move(s->list, s->work, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST);
    for (UINT i = 0; i < STEPS; ++i) {
        UINT at = i * (BYTES / STEPS & ~3u), end = i + 1 == STEPS ? BYTES : (i + 1) * (BYTES / STEPS & ~3u);
        ID3D12GraphicsCommandList_CopyBufferRegion(s->list, s->work, at, s->upload, slot * BYTES + at, end - at);
    }
    move(s->list, s->work, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(s->list, s->read, 2 * slot * BYTES, s->work, 0, BYTES);
    move(s->list, s->work, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
    if (FAILED(ID3D12GraphicsCommandList_Close(s->list)))
        return 0;
    // Ask for a value that no signal has announced, while older lists still run.
    int early = frame % 16 == 5;
    if (early && FAILED(ID3D12Fence_SetEventOnCompletion(s->fence, frame + 1, s->early)))
        return 0;
    ID3D12CommandList *both[] = {(ID3D12CommandList *)s->list, (ID3D12CommandList *)s->again};
    if (frame & 1) {
        ID3D12CommandQueue_ExecuteCommandLists(s->queue, 2, both);
    } else {
        ID3D12CommandQueue_ExecuteCommandLists(s->queue, 1, both);
        ID3D12CommandQueue_ExecuteCommandLists(s->queue, 1, both + 1);
    }
    // Mapping does not wait, and must not take the results for finished.
    D3D12_RANGE none = {0, 0};
    void *p;
    if (FAILED(ID3D12Resource_Map(s->read, 0, NULL, &p)) || p != s->out)
        return 0;
    ID3D12Resource_Unmap(s->read, 0, &none);
    // The first list is recorded again while its submission may still wait.
    if (FAILED(ID3D12GraphicsCommandList_Reset(s->list, s->pools[slot], NULL)))
        return 0;
    move(s->list, s->other, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(s->list, s->read, (2 * slot + 1) * BYTES, s->other, 0, BYTES);
    move(s->list, s->other, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
    if (FAILED(ID3D12GraphicsCommandList_Close(s->list)))
        return 0;
    ID3D12CommandQueue_ExecuteCommandLists(s->queue, 1, both);
    return SUCCEEDED(ID3D12CommandQueue_Signal(s->queue, s->fence, frame + 1)) &&
           (!early || WaitForSingleObject(s->early, 20000) == WAIT_OBJECT_0);
}

static BOOL CALLBACK inside(INIT_ONCE *once, void *arg, void **out) {
    (void)once, (void)out;
    Stream *s = arg;
    // Whole frames and their results from a callback, which may wait too.
    for (UINT i = 0; i < 2 * SLOTS; ++i)
        if (!submit(s, i))
            return FALSE;
    return wait_for(s, 2 * SLOTS, 0) && check(s, 2 * SLOTS - 1);
}

static DWORD WINAPI streams(void *arg) {
    static Stream all[3];
    UINT who = (UINT)(UINT_PTR)arg;
    Stream *s = &all[who];
    INIT_ONCE once = INIT_ONCE_STATIC_INIT;
    if (!open_stream(s, who + 1))
        return fail(10 + who), 0;
    if (!InitOnceExecuteOnce(&once, inside, s, NULL))
        return fail(20 + who), 0;
    if (FAILED(ID3D12Fence_Signal(s->fence, 0)))
        return fail(30 + who), 0;
    for (UINT frame = 0; frame < FRAMES && !failed; ++frame)
        if (!submit(s, frame))
            return fail(0x1000 * (who + 1) + frame), 0;
    if (!failed && (!wait_for(s, FRAMES, who) || !check(s, FRAMES - 1)))
        fail(40 + who);
    return 0;
}

static DWORD WINAPI churn(void *arg) {
    (void)arg;
    D3D12_DESCRIPTOR_HEAP_DESC views = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = 8};
    for (UINT n = 0; !stopping && !failed; ++n) {
        ID3D12Resource *r = buffer(n % 3 == 0 ? D3D12_HEAP_TYPE_DEFAULT : D3D12_HEAP_TYPE_UPLOAD, 65536 << n % 3,
                                   n % 3 == 0 ? D3D12_RESOURCE_STATE_COMMON : D3D12_RESOURCE_STATE_GENERIC_READ);
        ID3D12DescriptorHeap *heap = NULL;
        UINT *p;
        if (!r || FAILED(ID3D12Device_CreateDescriptorHeap(dev, &views, &IID_ID3D12DescriptorHeap, (void **)&heap)))
            return fail(50), 0;
        if (n % 3) {
            if (FAILED(ID3D12Resource_Map(r, 0, NULL, (void **)&p)))
                return fail(51), 0;
            p[n % 1024] = n;
            ID3D12Resource_Unmap(r, 0, NULL);
        }
        if (ID3D12DescriptorHeap_Release(heap) || ID3D12Resource_Release(r))
            return fail(52), 0;
    }
    return 0;
}

static DWORD WINAPI memory(void *arg) {
    (void)arg;
    for (UINT n = 0; !stopping && !failed; ++n) {
        BYTE *p = VirtualAlloc(NULL, 1 << 20, MEM_RESERVE | MEM_COMMIT, PAGE_READWRITE);
        DWORD old;
        if (!p)
            return fail(60), 0;
        // MOV EAX, imm32; RET
        p[4096] = 0xb8, *(UINT *)(p + 4097) = n, p[4101] = 0xc3;
        if (!VirtualProtect(p + 4096, 4096, PAGE_EXECUTE_READ, &old) || ((UINT(*)(void))(p + 4096))() != n ||
            !VirtualFree(p, 0, MEM_RELEASE))
            return fail(61), 0;
        if (n % 8 == 0)
            Sleep(0);
    }
    return 0;
}

uint64_t entry(void) {
    HANDLE all[5];
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
    for (UINT_PTR i = 0; i < 5; ++i)
        if (!(all[i] = CreateThread(NULL, 0, i < 3 ? streams : i == 3 ? churn : memory, (void *)i, 0, NULL)))
            return 2;
#ifdef BLACK_QUEUE_EXIT
    // Lists still wait in the queue and threads for their fences.
    Sleep(60);
    ExitProcess(failed ? (UINT)failed : 0x7e12);
#endif
    if (WaitForMultipleObjects(3, all, TRUE, 50000) != WAIT_OBJECT_0)
        fail(3);
    stopping = 1;
    if (WaitForMultipleObjects(2, all + 3, TRUE, 20000) != WAIT_OBJECT_0)
        fail(4);
    return failed ? (uint64_t)failed : 0xf1200e12;
}
