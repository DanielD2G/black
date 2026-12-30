// The interfaces of Steam that games ask for beyond statistics, and its screenshots.
// tools/check-steam-stats runs it against a simulated client. CAPTURE selects the program:
// none, or the version of Direct3D that draws the frames.
#define WIN32_LEAN_AND_MEAN
#define COBJMACROS
#define INITGUID
#define WIDL_C_INLINE_WRAPPERS
#include <windows.h>
#include <stdint.h>
#if CAPTURE == 11
#include <d3d11.h>
#include <dxgi1_3.h>
#elif CAPTURE == 12
#include <d3d12.h>
#include <dxgi1_4.h>
#endif

#define SDK __declspec(dllimport)
SDK int SteamAPI_Init(void);
SDK char SteamAPI_ISteamFriends_SetRichPresence(void *, const char *, const char *);
SDK int SteamAPI_GetHSteamUser(void);
SDK int SteamAPI_GetHSteamPipe(void);
SDK void *SteamInternal_CreateInterface(const char *);
SDK void *SteamAPI_ISteamClient_GetISteamUtils(void *, int, const char *);
SDK void *SteamAPI_ISteamClient_GetISteamUser(void *, int, int, const char *);
SDK void *SteamInternal_FindOrCreateUserInterface(int, const char *);
SDK void SteamAPI_RegisterCallback(void *, int);
SDK void SteamAPI_RunCallbacks(void);
SDK void SteamAPI_Shutdown(void);

int _fltused;

static void say(const char *format, ...) {
    static char line[512];
    va_list args;
    va_start(args, format);
    wvsprintfA(line, format, args);
    va_end(args);
    OutputDebugStringA(line);
}

static void *open(const char *name) {
    return SteamInternal_FindOrCreateUserInterface(SteamAPI_GetHSteamUser(), name);
}
#define METHOD(object, slot, result, ...) ((result (*)(void *, ##__VA_ARGS__))(*(void ***)(object))[slot])

#ifdef CAPTURE
typedef struct Listener { void **table; uint8_t flags; int32_t kind; int size; } Listener;
static volatile int events;
static void run(Listener *self, void *data) {
    if (self->kind == 2301)
        say("ready library=%d result=%d", ((uint32_t *)data)[0] != 0, ((int32_t *)data)[1]);
    else
        say("requested");
    ++events;
}
static void run_result(Listener *self, void *data, char failed, uint64_t call) {
    (void)failed, (void)call;
    run(self, data);
}
static int size_of(Listener *self) { return self->size; }
static void *table[] = {(void *)run_result, (void *)run, (void *)size_of};
static Listener listeners[] = {{table, 0, 0, 8}, {table, 0, 0, 1}};

enum { WIDTH = 200, HEIGHT = 120 };
static const float back[4] = {0.2f, 0.4f, 0.6f, 1};

#if CAPTURE == 11
static ID3D11DeviceContext *context;
static ID3D11RenderTargetView *view;
static IDXGISwapChain1 *chain;
static int prepare(void) {
    ID3D11Device *device;
    IDXGIFactory2 *factory;
    ID3D11Texture2D *target;
    DXGI_SWAP_CHAIN_DESC1 desc = {
        .Width = WIDTH, .Height = HEIGHT, .Format = DXGI_FORMAT_B8G8R8A8_UNORM, .SampleDesc = {1, 0},
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL};
    return SUCCEEDED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &device, NULL, &context)) &&
           SUCCEEDED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) &&
           SUCCEEDED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)device, GetDesktopWindow(), &desc, NULL, NULL, &chain)) &&
           SUCCEEDED(IDXGISwapChain1_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&target)) &&
           SUCCEEDED(ID3D11Device_CreateRenderTargetView(device, (ID3D11Resource *)target, NULL, &view));
}
static int frame(void) {
    ID3D11DeviceContext_OMSetRenderTargets(context, 1, &view, NULL);
    ID3D11DeviceContext_ClearRenderTargetView(context, view, back);
    return SUCCEEDED(IDXGISwapChain1_Present(chain, 0, 0));
}
#else
static ID3D12CommandQueue *queue;
static ID3D12CommandAllocator *allocator;
static ID3D12GraphicsCommandList *list;
static ID3D12Resource *targets[2];
static ID3D12Fence *fence;
static IDXGISwapChain3 *chain;
static D3D12_CPU_DESCRIPTOR_HANDLE views[2];
static int prepare(void) {
    ID3D12Device *device;
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *base;
    ID3D12DescriptorHeap *heap;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC slots = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 2};
    DXGI_SWAP_CHAIN_DESC1 desc = {
        .Width = WIDTH, .Height = HEIGHT, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&device)) ||
        FAILED(ID3D12Device_CreateCommandQueue(device, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(), &desc, NULL, NULL, &base)) ||
        FAILED(IDXGISwapChain1_QueryInterface(base, &IID_IDXGISwapChain3, (void **)&chain)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(device, &slots, &IID_ID3D12DescriptorHeap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(device, D3D12_COMMAND_LIST_TYPE_DIRECT, &IID_ID3D12CommandAllocator, (void **)&allocator)) ||
        FAILED(ID3D12Device_CreateCommandList(device, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, allocator, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(device, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 0;
    ID3D12GraphicsCommandList_Close(list);
    D3D12_CPU_DESCRIPTOR_HANDLE start = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(heap);
    for (unsigned i = 0; i < 2; ++i) {
        if (FAILED(IDXGISwapChain3_GetBuffer(chain, i, &IID_ID3D12Resource, (void **)&targets[i])))
            return 0;
        views[i].ptr = start.ptr + i * ID3D12Device_GetDescriptorHandleIncrementSize(device, D3D12_DESCRIPTOR_HEAP_TYPE_RTV);
        ID3D12Device_CreateRenderTargetView(device, targets[i], NULL, views[i]);
    }
    return 1;
}
static int frame(void) {
    static UINT64 value;
    static const D3D12_RECT corner = {0, 0, 50, 30};
    static const float front[4] = {1, 0, 0.8f, 1};
    UINT i = IDXGISwapChain3_GetCurrentBackBufferIndex(chain);
    D3D12_RESOURCE_BARRIER barrier = {.Transition = {targets[i], 0, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET}};
    if (FAILED(ID3D12CommandAllocator_Reset(allocator)) || FAILED(ID3D12GraphicsCommandList_Reset(list, allocator, NULL)))
        return 0;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, views[i], back, 0, NULL);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, views[i], front, 1, &corner);
    barrier.Transition.StateBefore = D3D12_RESOURCE_STATE_RENDER_TARGET;
    barrier.Transition.StateAfter = D3D12_RESOURCE_STATE_PRESENT;
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 0;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList **)&list);
    if (FAILED(IDXGISwapChain3_Present(chain, 0, 0)) || FAILED(ID3D12CommandQueue_Signal(queue, fence, ++value)))
        return 0;
    for (int n = 0; ID3D12Fence_GetCompletedValue(fence) < value; ++n) {
        if (n == 2000)
            return 0;
        Sleep(1);
    }
    return 1;
}
#endif

/// Present frames until Steam answers.
static int wait_event(int count) {
    for (int i = 0; i < 1000; ++i) {
        if (!frame())
            return 0;
        SteamAPI_RunCallbacks();
        if (events == count)
            return 1;
        Sleep(2);
    }
    return 0;
}

static int check(void) {
    static const uint8_t pixels[4 * 2 * 3] = {9, 8, 7};
    static uint8_t large[1 << 20];
    SteamAPI_RegisterCallback(&listeners[0], 2301);
    SteamAPI_RegisterCallback(&listeners[1], 2302);
    void *shots = open("STEAMSCREENSHOTS_INTERFACE_VERSION003");
    if (!prepare())
        return __LINE__;
    for (int i = 0; i < 3; ++i)
        if (!frame())
            return __LINE__;
    METHOD(shots, 2, void)(shots);
    // The second press falls in the same picture.
    METHOD(shots, 2, void)(shots);
    if (!wait_event(1))
        return __LINE__;
    // A later picture of the same chain.
    METHOD(shots, 2, void)(shots);
    if (!wait_event(2))
        return __LINE__;
    METHOD(shots, 3, void, char)(shots, 1);
    say("hooked %d", METHOD(shots, 7, char)(shots));
    METHOD(shots, 2, void)(shots);
    if (!wait_event(3))
        return __LINE__;
    say("write %d", METHOD(shots, 0, uint32_t, const void *, uint32_t, int, int)(shots, pixels, sizeof(pixels), 4, 2) != 0);
    say("short write %d", METHOD(shots, 0, uint32_t, const void *, uint32_t, int, int)(shots, pixels, sizeof(pixels), 4, 3) != 0);
    // These sides only match the size when their product wraps at 64 bits.
    say("huge write %d", METHOD(shots, 0, uint32_t, const void *, uint32_t, uint32_t, uint32_t)(shots, large, sizeof(large), 0xba300000, 0xeaa8d559) != 0);
    return 0;
}
#else
static int check(void) {
    uint64_t handles[16], id[3] = {~0ull, ~0ull, ~0ull};
    void *apps = open("STEAMAPPS_INTERFACE_VERSION009");
    // A C++ method returns its structure through a buffer and answers with its address.
    uint64_t *owner = METHOD(apps, 20, uint64_t *, uint64_t *)(apps, id);
    say("owner %d %x%08x", owner == id, (uint32_t)(id[0] >> 32), (uint32_t)id[0]);
    say("family sharing %d", METHOD(apps, 27, char)(apps));
    char beta[128] = "";
    say("beta %d %s", METHOD(apps, 15, char, char *, int)(apps, beta, sizeof(beta)), beta);

    for (int old = 0; old < 2; ++old) {
        void *friends = open(old ? "SteamFriends017" : "SteamFriends018");
        say("name %s", METHOD(friends, 0, const char *)(friends));
        say("state %d", METHOD(friends, 1 + old, int)(friends));
        say("friend %s", METHOD(friends, 6 + old, const char *, uint64_t)(friends, 0x0110000100000002));
        say("stranger [%s]", METHOD(friends, 6 + old, const char *, uint64_t)(friends, 5));
        id[0] = ~0ull;
        owner = METHOD(friends, 3 + old, uint64_t *, uint64_t *, int, int)(friends, id, 0, 4);
        say("friend by index %d %u", owner == id, (uint32_t)id[0]);
        say("clan [%s]", METHOD(friends, 19 + old, const char *, uint64_t)(friends, 5));
        if (old && SteamAPI_ISteamFriends_SetRichPresence(friends, "status", "x")) return 19;
        say("presence %d", METHOD(friends, 41 + 2 * old, char, const char *, const char *)(friends, "status", "x"));
    }

    void *input = open("SteamInput007");
    say("input %d", METHOD(input, 0, char, char)(input, 0));
    METHOD(input, 3, void, char)(input, 1);
    say("controllers %d", METHOD(input, 6, int, uint64_t *)(input, handles));
    say("type %d", METHOD(input, 37, int, uint64_t)(input, 1));
    uint8_t data[24];
    for (int i = 0; i < 24; ++i)
        data[i] = 0xee;
    void *old = open("SteamController008");
    void *stick = METHOD(old, 15, void *, void *, uint64_t, uint64_t)(old, data, 1, 2);
    say("stick %d %x %x %x", stick == data, data[0], data[12], data[13]);

    void *utils = open("SteamUtils011");
    say("language %s", METHOD(utils, 22, const char *)(utils));
    say("country [%s]", METHOD(utils, 4, const char *)(utils));

    void *timeline = open("STEAMTIMELINE_INTERFACE_V004");
    uint64_t event = METHOD(timeline, 3, uint64_t, const char *, const char *, const char *, uint32_t, float, int)(
        timeline, "Victoria", "Sala 3", "steam_crown", 7, -1.5f, 2);
    say("event %u", (uint32_t)event);
    return 0;
}
#endif

uint64_t entry(void) {
    if (!SteamAPI_Init())
        return 1;
#if !CAPTURE
    // The SDK gets the client first, then asks for user and pipe interfaces.
    void *client = SteamInternal_CreateInterface("SteamClient023");
    if (!client || client != SteamInternal_CreateInterface("SteamClient023")) return 3;
    int pipe = SteamAPI_GetHSteamPipe(), user = SteamAPI_GetHSteamUser();
    void *utils = METHOD(client, 9, void *, int, const char *)(client, pipe, "SteamUtils011");
    if (!utils || utils != open("SteamUtils011")) return 4;
    if (METHOD(client, 9, void *, int, const char *)(client, pipe + 1, "SteamUtils011")) return 5;
    void *player = METHOD(client, 5, void *, int, int, const char *)(client, user, pipe, "SteamUser023");
    if (!player || player != open("SteamUser023")) return 6;
    if (METHOD(client, 5, void *, int, int, const char *)(client, user + 1, pipe, "SteamUser023")) return 7;
    if (SteamAPI_ISteamClient_GetISteamUser(client, user, pipe, "SteamUser023") != player) return 8;
    if (SteamAPI_ISteamClient_GetISteamUtils(client, pipe, "SteamUtils011") != utils) return 9;
    if (SteamAPI_ISteamClient_GetISteamUtils(client, pipe + 1, "SteamUtils011")) return 10;
#endif
    int failed = check();
    if (failed) {
        say("stopped at line %d", failed);
        return 2;
    }
    SteamAPI_Shutdown();
    return 0x53544154;
}
