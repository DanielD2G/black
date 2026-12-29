#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>

// Cost in ns of a call that only the dispatcher answers, in a program with a
// second thread. Exit code: ns of the loop CASE.
//   0  no device
//   1  a Direct3D 11 device whose immediate context this thread uses
//   2  the same, with a state change between each two calls
//   3  a Direct3D 11 call that only the dispatcher answers
#ifndef ROUNDS
#define ROUNDS 400000
#endif

static DWORD WINAPI sleeper(void *event) {
    return WaitForSingleObject(event, INFINITE);
}

uint64_t entry(void) {
    LARGE_INTEGER f, a, b;
    HANDLE stop = CreateEventA(NULL, TRUE, FALSE, NULL);
    HANDLE other = CreateThread(NULL, 0, sleeper, stop, 0, NULL);
#if CASE
    ID3D11Device *dev;
    ID3D11DeviceContext *ctx;
    D3D11_VIEWPORT view = {0, 0, 64, 64, 0, 1};
    if (D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &dev, NULL, &ctx))
        return 0xdead;
    ID3D11DeviceContext_RSSetViewports(ctx, 1, &view);
#endif
    QueryPerformanceFrequency(&f);
    QueryPerformanceCounter(&a);
    for (int i = 0; i < ROUNDS; ++i) {
#if CASE == 2
        ID3D11DeviceContext_RSSetViewports(ctx, 1, &view);
#endif
#if CASE == 3
        ID3D11DeviceContext_GetType(ctx);
#else
        SetErrorMode(0);
#endif
    }
    QueryPerformanceCounter(&b);
    SetEvent(stop);
    WaitForSingleObject(other, INFINITE);
    return (uint64_t)(b.QuadPart - a.QuadPart) * 1000000 / f.QuadPart * 1000 / ROUNDS;
}
