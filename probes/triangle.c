#define COBJMACROS
#ifndef BLACK_FRAMES
#define BLACK_FRAMES 1800
#endif
#ifdef BLACK_INTERACTIVE
#define INITGUID
#include <xinput.h>
#include <dxgi1_3.h>
#include <stddef.h>
#endif
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"
#ifdef BLACK_TEST_PIXEL
#define ps BLACK_TEST_PIXEL
#endif

#ifdef BLACK_INTERACTIVE
#ifdef BLACK_WAITABLE
enum { WIDTH = 1920, HEIGHT = 1080 };
#else
enum { WIDTH = 960, HEIGHT = 540 };
#endif
_Static_assert(sizeof(DXGI_SWAP_CHAIN_DESC) == 72 && offsetof(DXGI_SWAP_CHAIN_DESC, OutputWindow) == 48,
               "DXGI swap chain ABI");
#else
enum { WIDTH = 128, HEIGHT = 96 };
#endif
static const float vertices[][8] = {
    {-0.75f,  0.75f, 0, 1, 1, 0, 0, 1},
    { 0.75f,  0.75f, 0, 1, 0, 1, 0, 1},
    {     0, -0.75f, 0, 1, 0, 0, 1, 1},
    {-0.75f,  0.75f, 0, 1, 0, 0, 1, 1},
    { 0.75f,  0.75f, 0, 1, 0, 1, 0, 1},
    {     0, -0.75f, 0, 1, 1, 0, 0, 1},
};
#ifdef BLACK_UINT_INPUT
#define vs uint11_vs
#endif
#if defined(BLACK_UNUSED_INPUT) || defined(BLACK_OMITTED_INPUT)
#define vs unused_vs
#endif
static const D3D11_INPUT_ELEMENT_DESC elements[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
#ifdef BLACK_UINT_INPUT
    {"RG", 0, DXGI_FORMAT_R32G32_UINT, 0, 16, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"BLUE", 0, DXGI_FORMAT_R32_UINT, 0, 24, D3D11_INPUT_PER_VERTEX_DATA, 0},
    {"KEY", 0, DXGI_FORMAT_R32_UINT, 0, 28, D3D11_INPUT_PER_VERTEX_DATA, 0},
#elif defined(BLACK_CONSTANT_R8)
    {"COLOR", 0, DXGI_FORMAT_R8_UNORM, 1, 1, D3D11_INPUT_PER_VERTEX_DATA, 0},
#else
    {"COLOR", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, D3D11_APPEND_ALIGNED_ELEMENT,
     D3D11_INPUT_PER_VERTEX_DATA, 0},
#endif
#ifdef BLACK_UNUSED_INPUT
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D11_INPUT_PER_VERTEX_DATA, 0},
#endif
};

static inline int channel(int actual, int numerator) {
    int expected = (numerator * 255 + 2304) / 4608;
    return actual >= expected - 1 && actual <= expected + 1;
}

#ifdef BLACK_SAMPLE_BACK
#include "target_sample11.h"
#endif

#ifdef BLACK_QUERY
// Present submits the frame. It may return before the GPU has drawn it.
static HRESULT poll(ID3D11DeviceContext *ctx, ID3D11Asynchronous *query, void *data, UINT size) {
    HRESULT hr;
    for (UINT i = 0; (hr = ID3D11DeviceContext_GetData(ctx, query, data, size,
                                                        D3D11_ASYNC_GETDATA_DONOTFLUSH)) == S_FALSE && i < 2000; ++i)
        Sleep(1);
    return hr;
}
#endif

uint64_t entry(void) {
    ID3D11Device *device;
    ID3D11DeviceContext *ctx;
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0,
                                 D3D11_SDK_VERSION, &device, NULL, &ctx)))
        return 1;
#ifdef BLACK_INTERACTIVE
    IDXGIFactory1 *factory;
    IDXGISwapChain *chain;
    ID3D11Texture2D *target;
    ID3D11RenderTargetView *view;
#ifdef BLACK_MODERN
    IDXGIFactory2 *modern;
    IDXGISwapChain1 *swap1;
    HWND hwnd = GetDesktopWindow(), window;
    DXGI_SWAP_CHAIN_DESC1 info, desc = {
        .Width = WIDTH, .Height = HEIGHT, .Format = DXGI_FORMAT_B8G8R8A8_UNORM,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL};
    DXGI_SWAP_CHAIN_FULLSCREEN_DESC *mode = NULL;
#ifdef BLACK_WAITABLE
    DXGI_SWAP_CHAIN_FULLSCREEN_DESC fullscreen = {.RefreshRate = {0, 1}, .Windowed = TRUE};
    mode = &fullscreen;
    desc.Format = DXGI_FORMAT_R8G8B8A8_UNORM;
    desc.BufferUsage |= DXGI_USAGE_SHADER_INPUT;
    desc.Flags = DXGI_SWAP_CHAIN_FLAG_ALLOW_MODE_SWITCH | DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;
#endif
    ID3D11Device *owner;
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&modern)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(modern, (IUnknown *)device, hwnd, &desc,
                                                    mode, NULL, &swap1)) ||
        FAILED(IDXGISwapChain1_GetDesc1(swap1, &info)) || info.BufferCount != 2 ||
        info.Width != WIDTH || info.Height != HEIGHT || info.Format != desc.Format ||
        FAILED(IDXGISwapChain1_GetHwnd(swap1, &window)) || window != hwnd ||
        FAILED(IDXGISwapChain1_GetDevice(swap1, &IID_ID3D11Device, (void **)&owner)) || owner != device ||
        FAILED(IDXGISwapChain1_Present(swap1, 0, DXGI_PRESENT_TEST)))
        return 21;
    ID3D11Device_Release(owner);
#ifdef BLACK_WAITABLE
    IDXGISwapChain2 *swap2;
    DXGI_SWAP_CHAIN_FULLSCREEN_DESC observed;
    UINT latency;
    if (info.Flags != desc.Flags || info.BufferUsage != desc.BufferUsage ||
        FAILED(IDXGISwapChain1_GetFullscreenDesc(swap1, &observed)) || !observed.Windowed ||
        observed.RefreshRate.Denominator != 1 ||
        FAILED(IDXGISwapChain1_QueryInterface(swap1, &IID_IDXGISwapChain2, (void **)&swap2)) ||
        FAILED(IDXGISwapChain2_GetMaximumFrameLatency(swap2, &latency)) || latency != 1 ||
        SUCCEEDED(IDXGISwapChain2_SetMaximumFrameLatency(swap2, 0)) ||
        SUCCEEDED(IDXGISwapChain2_SetMaximumFrameLatency(swap2, 17)))
        return 31;
    HANDLE ready = IDXGISwapChain2_GetFrameLatencyWaitableObject(swap2);
    if (!ready || ready != IDXGISwapChain2_GetFrameLatencyWaitableObject(swap2) ||
        FAILED(IDXGISwapChain2_SetMaximumFrameLatency(swap2, 2)) ||
        FAILED(IDXGISwapChain2_GetMaximumFrameLatency(swap2, &latency)) || latency != 2 ||
        FAILED(IDXGISwapChain2_SetMaximumFrameLatency(swap2, 1)))
        return 32;
    IDXGISwapChain2_Release(swap2);
#endif
    factory = (IDXGIFactory1 *)modern;
    chain = (IDXGISwapChain *)swap1;
    DXGI_PRESENT_PARAMETERS params = {0};
#else
    DXGI_SWAP_CHAIN_DESC swap = {
        .BufferDesc = {.Width = WIDTH, .Height = HEIGHT, .Format = DXGI_FORMAT_R8G8B8A8_UNORM},
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 3,
        .OutputWindow = GetDesktopWindow(), .Windowed = TRUE, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory)) ||
        FAILED(IDXGIFactory1_CreateSwapChain(factory, (IUnknown *)device, &swap, &chain)))
        return 2;
#endif
    if (FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(device, (ID3D11Resource *)target, NULL, &view)))
        return 2;
#ifdef BLACK_WAITABLE
    D3D11_TEXTURE2D_DESC texture;
    D3D11_RENDER_TARGET_VIEW_DESC rt;
    D3D11_RESOURCE_DIMENSION dim;
    ID3D11Texture2D_GetDesc(target, &texture);
    ID3D11Texture2D_GetType(target, &dim);
    ID3D11RenderTargetView_GetDesc(view, &rt);
    if (texture.Width != WIDTH || texture.Height != HEIGHT || texture.Format != desc.Format ||
        texture.BindFlags != (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE) ||
        dim != D3D11_RESOURCE_DIMENSION_TEXTURE2D || rt.Format != desc.Format ||
        rt.ViewDimension != D3D11_RTV_DIMENSION_TEXTURE2D || rt.Texture2D.MipSlice != 0)
        return 35;
    ID3D11Resource *back;
    if (FAILED(IDXGISwapChain_GetBuffer(chain, 0, &IID_ID3D11Resource, (void **)&back)) ||
        back != (ID3D11Resource *)target)
        return 39;
    ID3D11Resource_Release(back);
    ID3D11Texture2D_Release(target);
    ID3D11RenderTargetView_GetResource(view, &back);
    if (FAILED(ID3D11Resource_QueryInterface(back, &IID_ID3D11Texture2D, (void **)&target)) ||
        (ID3D11Resource *)target != back)
        return 36;
    ID3D11Resource_Release(back);
    ID3D11RenderTargetView *second;
    rt.Texture2D.MipSlice = 1;
    if (SUCCEEDED(ID3D11Device_CreateRenderTargetView(device, back, &rt, &second)) || second)
        return 37;
    rt.Texture2D.MipSlice = 0;
    if (FAILED(ID3D11Device_CreateRenderTargetView(device, back, &rt, &second)))
        return 38;
    ID3D11RenderTargetView_Release(second);
#ifdef BLACK_SAMPLE_BACK
    int error = sample_back_buffer(device, ctx, (ID3D11Resource *)target, view);
    if (error)
        return error;
#endif
#endif
#else
    D3D11_TEXTURE2D_DESC desc = {
        .Width = WIDTH, .Height = HEIGHT, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Usage = D3D11_USAGE_DEFAULT, .BindFlags = D3D11_BIND_RENDER_TARGET};
    ID3D11Texture2D *target, *staging;
    ID3D11RenderTargetView *view;
    if (FAILED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &target)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(device, (ID3D11Resource *)target, NULL, &view)))
        return 2;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.BindFlags = 0;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(device, &desc, NULL, &staging)))
        return 3;
#endif
    ID3D11VertexShader *vertex;
    ID3D11PixelShader *pixel;
    ID3D11InputLayout *layout;
    ID3D11Buffer *buffer;
    if (FAILED(ID3D11Device_CreateVertexShader(device, vs, sizeof(vs), NULL, &vertex)) ||
        FAILED(ID3D11Device_CreatePixelShader(device, ps, sizeof(ps), NULL, &pixel)) ||
        FAILED(ID3D11Device_CreateInputLayout(device, elements, sizeof(elements) / sizeof(*elements),
                                               vs, sizeof(vs), &layout)))
        return 4;
    D3D11_BUFFER_DESC vb = {.ByteWidth = sizeof(vertices), .Usage = D3D11_USAGE_IMMUTABLE,
                            .BindFlags = D3D11_BIND_VERTEX_BUFFER};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = vertices};
    if (FAILED(ID3D11Device_CreateBuffer(device, &vb, &data, &buffer)))
        return 5;
#ifdef BLACK_CONSTANT_R8
    ID3D11Buffer *constant;
    const BYTE colors[] = {51, 0, 33, 91, 89, 255, 19, 32};
    UINT support;
    vb.ByteWidth = sizeof(colors);
    data.pSysMem = colors;
    if (FAILED(ID3D11Device_CheckFormatSupport(device, DXGI_FORMAT_R8_UNORM, &support)) ||
        !(support & D3D11_FORMAT_SUPPORT_IA_VERTEX_BUFFER) ||
        FAILED(ID3D11Device_CreateBuffer(device, &vb, &data, &constant)))
        return 41;
#endif
    UINT stride = sizeof(vertices[0]), offset = 0;
    D3D11_VIEWPORT viewport = {0, 0, WIDTH, HEIGHT, 0, 1};
    ID3D11DeviceContext_IASetInputLayout(ctx, layout);
    ID3D11DeviceContext_IASetVertexBuffers(ctx, 0, 1, &buffer, &stride, &offset);
    ID3D11DeviceContext_IASetPrimitiveTopology(ctx, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D11DeviceContext_VSSetShader(ctx, vertex, NULL, 0);
    ID3D11DeviceContext_PSSetShader(ctx, pixel, NULL, 0);
#ifdef BLACK_INTERACTIVE
    const FLOAT dark[] = {0.025f, 0.035f, 0.055f, 1};
    unsigned events = 0;
#ifdef BLACK_QUERY
    ID3D11Query *queries[4];
    const D3D11_QUERY kinds[] = {D3D11_QUERY_TIMESTAMP_DISJOINT, D3D11_QUERY_TIMESTAMP,
                                  D3D11_QUERY_TIMESTAMP, D3D11_QUERY_EVENT};
    for (unsigned q = 0; q < 4; ++q) {
        D3D11_QUERY_DESC desc = {kinds[q], 0};
        if (FAILED(ID3D11Device_CreateQuery(device, &desc, &queries[q])))
            return 23;
    }
#define ASYNC(q) ((ID3D11Asynchronous *)queries[q])
#define POLL(q, p) poll(ctx, ASYNC(q), p, sizeof(*(p)))
#endif
    viewport.Width = WIDTH * 0.70f;
    viewport.Height = HEIGHT * 0.70f;
    for (unsigned i = 0; i < BLACK_FRAMES; ++i) {
#ifdef BLACK_WAITABLE
        if (WaitForSingleObject(ready, 0) != WAIT_OBJECT_0 ||
            WaitForSingleObject(ready, 0) != WAIT_TIMEOUT)
            return 33;
#endif
        XINPUT_STATE state;
        int x = 0, y = 0, pressed = 0;
        DWORD rc = XInputGetState(0, &state);
        if (rc == ERROR_SUCCESS) {
            x = state.Gamepad.sThumbLX;
            y = state.Gamepad.sThumbLY;
            pressed = (state.Gamepad.wButtons & XINPUT_GAMEPAD_A) != 0;
            events |= 1;
            if (pressed)
                events |= 2;
            if (x < -4096 || x > 4096 || y < -4096 || y > 4096)
                events |= 4;
        } else if (rc != ERROR_DEVICE_NOT_CONNECTED) {
            return 11;
        }
        viewport.TopLeftX = (float)(((x + 32768) * 288) >> 16);
        viewport.TopLeftY = (float)(((32767 - y) * 162) >> 16);
        ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
        ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
#ifdef BLACK_QUERY
#ifdef BLACK_QUERY_BURST
        ID3D11Query *burst[66];
        D3D11_QUERY_DESC extra = {D3D11_QUERY_EVENT, 0};
        for (unsigned j = 0; j < 66; ++j) {
            if (FAILED(ID3D11Device_CreateQuery(device, &extra, &burst[j])))
                return 25;
            ID3D11DeviceContext_End(ctx, (ID3D11Asynchronous *)burst[j]);
            ID3D11DeviceContext_End(ctx, (ID3D11Asynchronous *)burst[j]);
        }
        ID3D11Query_Release(burst[0]);
#endif
        ID3D11DeviceContext_Begin(ctx, ASYNC(0));
        ID3D11DeviceContext_End(ctx, ASYNC(1));
#endif
        ID3D11DeviceContext_ClearRenderTargetView(ctx, view, dark);
        ID3D11DeviceContext_Draw(ctx, 3, pressed ? 3 : 0);
#ifdef BLACK_QUERY
        ID3D11DeviceContext_End(ctx, ASYNC(2));
        ID3D11DeviceContext_End(ctx, ASYNC(0));
        ID3D11DeviceContext_End(ctx, ASYNC(3));
#endif
#ifdef BLACK_MODERN
        if (FAILED(IDXGISwapChain1_Present1(swap1, 0, 0, &params)))
#else
        if (FAILED(IDXGISwapChain_Present(chain, 1, 0)))
#endif
            return 12;
#ifdef BLACK_QUERY
#ifdef BLACK_QUERY_BURST
        for (unsigned j = 1; j < 66; ++j) {
            BOOL result = 0;
            if (poll(ctx, (ID3D11Asynchronous *)burst[j], &result, 4) != S_OK || !result)
                return 26;
            ID3D11Query_Release(burst[j]);
        }
#endif
        D3D11_QUERY_DATA_TIMESTAMP_DISJOINT freq;
        UINT64 t0, t1, again;
        BOOL done;
        if (POLL(3, &done) != S_OK || !done || POLL(0, &freq) != S_OK || !freq.Frequency ||
            POLL(1, &t0) != S_OK || POLL(2, &t1) != S_OK || !(t0 | t1) ||
            (!freq.Disjoint && t1 < t0) || POLL(2, &again) != S_OK || again != t1)
            return 24;
#endif
    }
#ifdef BLACK_QUERY
    for (unsigned q = 0; q < 4; ++q)
        ID3D11Query_Release(queries[q]);
#endif
    UINT frames;
    if (FAILED(IDXGISwapChain_GetLastPresentCount(chain, &frames)) || frames != BLACK_FRAMES)
        return 22;
    unsigned verified = BLACK_FRAMES | (events << 16);
#else
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &viewport);
    const FLOAT black[] = {0, 0, 0, 1};
    unsigned verified = 0;
#ifdef BLACK_RASTER_DRAW
    ID3D11RasterizerState *front, *reverse;
    D3D11_RASTERIZER_DESC raster = {.FillMode = D3D11_FILL_SOLID, .CullMode = D3D11_CULL_FRONT,
                                    .DepthClipEnable = TRUE};
    if (FAILED(ID3D11Device_CreateRasterizerState(device, &raster, &front))) return 40;
    raster.FrontCounterClockwise = TRUE;
    if (FAILED(ID3D11Device_CreateRasterizerState(device, &raster, &reverse))) return 41;
#elif defined(BLACK_SCISSOR_DRAW)
    ID3D11RasterizerState *clipped;
    const D3D11_RASTERIZER_DESC raster = {.FillMode = D3D11_FILL_SOLID, .CullMode = D3D11_CULL_BACK,
                                         .DepthClipEnable = TRUE, .ScissorEnable = TRUE};
    if (FAILED(ID3D11Device_CreateRasterizerState(device, &raster, &clipped))) return 42;
#endif
    for (unsigned i = 0; i < 2; ++i) {
        ID3D11DeviceContext_ClearRenderTargetView(ctx, view, black);
#ifdef BLACK_RASTER_DRAW
        ID3D11DeviceContext_RSSetState(ctx, i ? reverse : NULL);
#endif
#ifdef BLACK_SCISSOR_DRAW
        if (!i) {
            const D3D11_RECT a = {-9, -16, 57, 34}, b = {70, 19, 32000, 24000};
            ID3D11DeviceContext_RSSetState(ctx, clipped);
            ID3D11DeviceContext_Draw(ctx, 3, 3); // Enabled without a rectangle.
            ID3D11DeviceContext_RSSetScissorRects(ctx, 1, &a);
            ID3D11DeviceContext_Draw(ctx, 3, 0);
            ID3D11DeviceContext_RSSetScissorRects(ctx, 1, &b);
        } else {
            ID3D11DeviceContext_RSSetState(ctx, NULL);
        }
#endif
#ifdef BLACK_CONSTANT_R8
        UINT zero = 0, start = 4 * i;
        ID3D11DeviceContext_IASetVertexBuffers(ctx, 1, 1, &constant, &zero, &start);
#endif
        ID3D11DeviceContext_Draw(ctx, 3, i * 3);
#ifdef BLACK_SCISSOR_DRAW
        if (i) {
            const D3D11_RECT empty = {12, 20, 12, 70}, outside = {180, 0, 220, 32};
            ID3D11DeviceContext_RSSetState(ctx, clipped);
            ID3D11DeviceContext_Draw(ctx, 3, 0); // The last rectangle survives RSSetState(NULL).
            ID3D11DeviceContext_RSSetScissorRects(ctx, 1, &empty);
            ID3D11DeviceContext_Draw(ctx, 3, 0);
            ID3D11DeviceContext_RSSetScissorRects(ctx, 1, &outside);
            ID3D11DeviceContext_Draw(ctx, 3, 0);
        }
#endif
#ifdef BLACK_RASTER_DRAW
        ID3D11DeviceContext_RSSetState(ctx, front);
        ID3D11DeviceContext_Draw(ctx, 3, (1 - i) * 3);
#endif
        ID3D11DeviceContext_CopyResource(ctx, (ID3D11Resource *)staging, (ID3D11Resource *)target);
        D3D11_MAPPED_SUBRESOURCE map;
        if (FAILED(ID3D11DeviceContext_Map(ctx, (ID3D11Resource *)staging, 0, D3D11_MAP_READ, 0, &map)))
            return 6;
        unsigned covered = 0;
        for (int y = 0; y < HEIGHT; ++y) {
            const BYTE *row = (const BYTE *)map.pData + y * map.RowPitch;
            for (int x = 0; x < WIDTH; ++x) {
                // Barycentric weights at pixel centers for (16,12), (112,12), (64,84).
                int bottom = 4 * (2*y - 23);
                int right = 3 * (2*x - 31) - bottom/2;
                int left = 576 - right - bottom;
                const BYTE *p = row + 4*x;
                if (p[3] != 255)
                    return 7;
                int outside = left < 0 || right < 0 || bottom < 0;
                unsigned color = i;
#ifdef BLACK_SCISSOR_DRAW
                int second = x >= 70 && y >= 19;
                outside |= !i && !second && !(x < 57 && y < 34);
                if (second) color = 0;
#endif
                if (outside) {
                    if (p[0] || p[1] || p[2])
                        return 8;
                } else {
#ifdef BLACK_CONSTANT_R8
                    if (!channel(p[0], color ? 4032 : 576) || !channel(p[1], 1152) || p[2])
                        return 9;
#else
                    int b = color ? left : bottom;
#ifdef BLACK_FRAG_COORD
                    if (!channel(p[0], 18*(2*x+1)) || !channel(p[1], 24*(2*y+1)) ||
                        !channel(p[2], 8*b))
                        return 9;
#else
                    int r = color ? bottom : left;
                    if (!channel(p[0], 6*r+576) || !channel(p[1], 4*right+1152) ||
                        !channel(p[2], 8*b))
                        return 9;
#endif
#endif
                    ++covered;
                }
                ++verified;
            }
        }
        unsigned expected = 3456;
#ifdef BLACK_SCISSOR_DRAW
        if (!i) expected = 1786;
#endif
        if (covered != expected)
            return 10;
        ID3D11DeviceContext_Unmap(ctx, (ID3D11Resource *)staging, 0);
    }
#ifdef BLACK_RASTER_DRAW
    ID3D11DeviceContext_RSSetState(ctx, NULL);
    ID3D11RasterizerState_Release(front);
    ID3D11RasterizerState_Release(reverse);
#elif defined(BLACK_SCISSOR_DRAW)
    ID3D11DeviceContext_RSSetState(ctx, NULL);
    ID3D11RasterizerState_Release(clipped);
#endif
#endif
#ifdef BLACK_CONSTANT_R8
    ID3D11Buffer_Release(constant);
#endif
    ID3D11Buffer_Release(buffer);
    ID3D11InputLayout_Release(layout);
    ID3D11PixelShader_Release(pixel);
    ID3D11VertexShader_Release(vertex);
#ifdef BLACK_INTERACTIVE
#ifdef BLACK_WAITABLE
    if (WaitForSingleObject(ready, 0) != WAIT_OBJECT_0 || !CloseHandle(ready))
        return 34;
#endif
    IDXGISwapChain_Release(chain);
    IDXGIFactory1_Release(factory);
#else
    ID3D11Texture2D_Release(staging);
#endif
    ID3D11RenderTargetView_Release(view);
    ID3D11Texture2D_Release(target);
    ID3D11DeviceContext_Release(ctx);
    ID3D11Device_Release(device);
    return verified;
}
