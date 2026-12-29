#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>

// One thread uses the immediate context, and others need the same device at the
// same time: they create and release objects, take the context over in turns,
// and one of them dies in between. Every result has to be the one of a program
// that does it all in order.
#define RES(p) ((ID3D11Resource *)(p))
enum { SIDE = 16, PART = 4, WORKERS = 3, OBJECTS = 400, ROUNDS = 1500, TURNS = 300 };

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;
static ID3D11Texture2D *image, *part, *stage;
static ID3D11RenderTargetView *view;
static ID3D11Buffer *constants;
static HANDLE turn[2];
static volatile LONG failed, made;

static void fail(LONG code) {
    InterlockedCompareExchange(&failed, code, 0);
}

static HRESULT texture(UINT usage, UINT bind, UINT access, ID3D11Texture2D **out) {
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .Usage = usage, .BindFlags = bind, .CPUAccessFlags = access};
    return ID3D11Device_CreateTexture2D(dev, &desc, NULL, out);
}

static UINT texel(UINT color, UINT i) {
    return 0xff000000u | ((color * 0x10305 + i * 0x70b01) & 0xffffff);
}

// Puts new texels in the second texture and copies them to the first one.
static void patch(UINT color) {
    static const D3D11_BOX box = {4, 8, 0, 4 + PART, 8 + PART, 1};
    UINT texels[PART * PART];
    for (UINT i = 0; i < PART * PART; ++i)
        texels[i] = texel(color, i);
    ID3D11DeviceContext_UpdateSubresource(ctx, RES(part), 0, &box, texels, PART * 4, 0);
    ID3D11DeviceContext_CopySubresourceRegion(ctx, RES(image), 0, 8, 2, 0, RES(part), 0, &box);
}

// Clears the image and reads it back, with calls in between that stay in
// translated code and calls that have to stop it.
static int paint(UINT i) {
    const FLOAT color[4] = {(i & 1) ? 1.f : 0.f, (i & 2) ? 1.f : 0.f, (i & 4) ? 1.f : 0.f, 1};
    const UINT want = 0xff000000u | ((i & 1) ? 0xff : 0) | ((i & 2) ? 0xff00 : 0) | ((i & 4) ? 0xff0000 : 0);
    const D3D11_VIEWPORT port = {0, 0, SIDE, SIDE, 0, 1};
    D3D11_VIEWPORT got[1];
    D3D11_MAPPED_SUBRESOURCE map;
    UINT count = 1;
    ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &port);
    ID3D11DeviceContext_VSSetConstantBuffers(ctx, 0, 1, &constants);
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(constants), 0, D3D11_MAP_WRITE_DISCARD, 0, &map)))
        return 1;
    *(UINT *)map.pData = i;
    ID3D11DeviceContext_Unmap(ctx, RES(constants), 0);
    ID3D11DeviceContext_ClearRenderTargetView(ctx, view, color);
    patch(i);
    ID3D11DeviceContext_RSGetViewports(ctx, &count, got);
    if (count != 1 || got[0].Width != SIDE)
        return 2;
    if (i % 8)
        return 0;
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(image));
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return 3;
    const UINT got_color = *(const UINT *)((const BYTE *)map.pData + (SIDE - 1) * map.RowPitch);
    const UINT got_part = ((const UINT *)((const BYTE *)map.pData + (2 + 3) * map.RowPitch))[8 + 1];
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    if (got_part != texel(i, 3 * PART + 1))
        return 5;
    return got_color == want ? 0 : 4;
}

static DWORD WINAPI objects(void *arg) {
    for (UINT i = 0; i < OBJECTS && !failed; ++i) {
        ID3D11Texture2D *made_here;
        ID3D11RenderTargetView *target;
        D3D11_TEXTURE2D_DESC desc;
        if (FAILED(texture(D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE, 0, &made_here))) {
            fail(0x100);
            break;
        }
        ID3D11Texture2D_GetDesc(made_here, &desc);
        if (desc.Width != SIDE || FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(made_here), NULL, &target))) {
            fail(0x101);
            break;
        }
        ID3D11RenderTargetView_Release(target);
        ID3D11Texture2D_Release(made_here);
        InterlockedIncrement(&made);
    }
    return (DWORD)(uintptr_t)arg;
}

// The context goes back and forth with every turn.
static DWORD WINAPI partner(void *arg) {
    (void)arg;
    for (UINT i = 1; i < TURNS; i += 2) {
        WaitForSingleObject(turn[1], INFINITE);
        const int rc = paint(i * 8);
        if (rc)
            fail(0x200 + rc);
        SetEvent(turn[0]);
    }
    // Leaves right after using the context, so it dies with the device.
    return 0;
}

// Leaves nothing mapped wherever it is stopped.
static DWORD WINAPI endless(void *arg) {
    const FLOAT color[4] = {1, 1, 1, 1};
    D3D11_VIEWPORT got[1];
    while (arg) {
        UINT count = 1;
        for (UINT i = 0; i < 64; ++i) {
            ID3D11DeviceContext_OMSetRenderTargets(ctx, 1, &view, NULL);
            ID3D11DeviceContext_ClearRenderTargetView(ctx, view, color);
        }
        patch(count);
        ID3D11DeviceContext_RSGetViewports(ctx, &count, got);
    }
    return 0;
}

uint64_t entry(void) {
    HANDLE workers[WORKERS];
    const D3D11_BUFFER_DESC buffer = {.ByteWidth = 256, .Usage = D3D11_USAGE_DYNAMIC,
        .BindFlags = D3D11_BIND_CONSTANT_BUFFER, .CPUAccessFlags = D3D11_CPU_ACCESS_WRITE};
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION,
                                 &dev, NULL, &ctx)) ||
        FAILED(texture(D3D11_USAGE_DEFAULT, D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE, 0, &image)) ||
        FAILED(texture(D3D11_USAGE_DEFAULT, D3D11_BIND_SHADER_RESOURCE, 0, &part)) ||
        FAILED(texture(D3D11_USAGE_STAGING, 0, D3D11_CPU_ACCESS_READ, &stage)) ||
        FAILED(ID3D11Device_CreateRenderTargetView(dev, RES(image), NULL, &view)) ||
        FAILED(ID3D11Device_CreateBuffer(dev, &buffer, NULL, &constants)))
        return 1;
    for (UINT i = 0; i < WORKERS; ++i)
        workers[i] = CreateThread(NULL, 0, objects, (void *)(uintptr_t)i, 0, NULL);
    for (UINT i = 0; (i < ROUNDS || made < WORKERS * OBJECTS) && !failed; ++i) {
        const int rc = paint(i);
        if (rc)
            return 0x10 + rc;
    }
    if (WaitForMultipleObjects(WORKERS, workers, TRUE, INFINITE) != WAIT_OBJECT_0 || failed)
        return 0x1000 + failed;
    turn[0] = CreateEventA(NULL, FALSE, FALSE, NULL);
    turn[1] = CreateEventA(NULL, FALSE, FALSE, NULL);
    HANDLE other = CreateThread(NULL, 0, partner, NULL, 0, NULL);
    for (UINT i = 0; i < TURNS; i += 2) {
        const int rc = paint(i * 8);
        if (rc)
            return 0x20 + rc;
        SetEvent(turn[1]);
        WaitForSingleObject(turn[0], INFINITE);
    }
    WaitForSingleObject(other, INFINITE);
    if (failed)
        return 0x1000 + failed;
    const int rc = paint(8 * 5);
    if (rc)
        return 0x30 + rc;
    // A thread that never leaves is stopped with the device in its hands, and
    // the context has to work for the next one.
    for (UINT i = 0; i < 8; ++i) {
        other = CreateThread(NULL, 0, endless, dev, 0, NULL);
        Sleep(5);
        SuspendThread(other);
        const HRESULT reason = ID3D11Device_GetDeviceRemovedReason(dev);
        TerminateThread(other, 0);
        WaitForSingleObject(other, INFINITE);
        if (FAILED(reason) || failed)
            return 0x2000 + failed;
        if (paint(8 * i))
            return 0x40 + i;
    }
    // The program ends while another thread still uses the device.
    CreateThread(NULL, 0, endless, dev, 0, NULL);
    Sleep(5);
    return 0x10a11011;
}
