// The swap chain marks where a frame starts and ends, and its last buffer is
// the image that a repetition has to give back.
#pragma once

static void open_image(void) {
    if (gpu.image || !swap_desc.Width)
        return;
    gpu.image_pitch = align(swap_desc.Width * 4, ROW);
    gpu.image = readback((u64)gpu.image_pitch * swap_desc.Height, &gpu.pixels);
}

// Once a list leaves its buffer ready to present, the buffer cannot be read.
// So the copy goes in the list of the program, right before that barrier.
static void image_before_present(List *l, u32 n, const D3D12_RESOURCE_BARRIER *b) {
    if (!gpu.image)
        return;
    for (u32 i = 0; i < n; ++i) {
        if (b[i].Type != D3D12_RESOURCE_BARRIER_TYPE_TRANSITION || (b[i].Flags & 1) ||
            b[i].Transition.StateAfter != D3D12_RESOURCE_STATE_PRESENT)
            continue;
        OPEN();
        Obj *o = find(b[i].Transition.pResource);
        int ours = o && o->res.swap;
        SHUT();
        if (!ours)
            continue;
        D3D12_RESOURCE_BARRIER t = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
                                    .Transition = {o->ptr, 0, b[i].Transition.StateBefore,
                                                   D3D12_RESOURCE_STATE_COPY_SOURCE}};
        int turns = t.Transition.StateBefore != D3D12_RESOURCE_STATE_COPY_SOURCE;
        if (turns)
            real_list.ResourceBarrier(l, 1, &t);
        D3D12_TEXTURE_COPY_LOCATION from = {.pResource = o->ptr, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX};
        D3D12_TEXTURE_COPY_LOCATION to = {
            .pResource = gpu.image, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
            .PlacedFootprint = {0, {swap_desc.Format, swap_desc.Width, swap_desc.Height, 1, gpu.image_pitch}}};
        real_list.CopyTextureRegion(l, &to, 0, 0, 0, &from, NULL);
        if (turns) {
            t.Transition.StateBefore = D3D12_RESOURCE_STATE_COPY_SOURCE;
            t.Transition.StateAfter = b[i].Transition.StateBefore;
            real_list.ResourceBarrier(l, 1, &t);
        }
        gpu.image_ready = 1;
    }
}

static void before_present(IDXGISwapChain4 *s, UINT sync, UINT flags) {
    if (!armed || (flags & DXGI_PRESENT_TEST))
        return;
    OPEN();
    u32 *w = event(Q_PRESENT, 0, 12);
    w[0] = sync, w[1] = flags, w[2] = real_swap.GetCurrentBackBufferIndex(s);
    SHUT();
}

static void after_present(IDXGISwapChain4 *s, UINT flags) {
    if (whole || (flags & DXGI_PRESENT_TEST))
        return;
    OPEN();
    if (armed == 2) {
        finish();
    } else if (armed == 1) {
        if (!--preroll) {
            boundary();
            head.swap_index = real_swap.GetCurrentBackBufferIndex(s);
        }
    } else if (host(0, 0, NULL, 0) == 1) {
        if (open_gpu()) {
            open_image();
            gpu.image_ready = 0;
            arm();
        }
    }
    SHUT();
}

static HRESULT WINAPI swap_present(IDXGISwapChain4 *s, UINT sync, UINT flags) {
    before_present(s, sync, flags);
    HRESULT hr = real_swap.Present(s, sync, flags);
    after_present(s, flags);
    return hr;
}

static HRESULT WINAPI swap_present1(IDXGISwapChain4 *s, UINT sync, UINT flags, const DXGI_PRESENT_PARAMETERS *p) {
    before_present(s, sync, flags);
    HRESULT hr = real_swap.Present1(s, sync, flags, p);
    after_present(s, flags);
    return hr;
}

static HRESULT WINAPI swap_buffer(IDXGISwapChain4 *s, UINT i, REFIID iid, void **out) {
    HRESULT hr = real_swap.GetBuffer(s, i, iid, out);
    if (!MADE(out))
        return hr;
    OPEN();
    ID3D12Resource *r = *out;
    Obj *o = find(r);
    if (!o || !o->res.swap) {
        D3D12_RESOURCE_DESC desc;
        D3D12_HEAP_PROPERTIES props = {.Type = D3D12_HEAP_TYPE_DEFAULT, .CreationNodeMask = 1, .VisibleNodeMask = 1};
        r->lpVtbl->GetDesc(r, &desc);
        o = add_resource(r, &desc, &props, 0, D3D12_RESOURCE_STATE_PRESENT, NULL, NULL, 0);
    }
    o->res.swap = i + 1;
    SHUT();
    return hr;
}

static void forget_buffers(void) {
    OPEN();
    for (u32 i = 1; i <= object_count; ++i)
        if (objects[i] && !objects[i]->dead && objects[i]->res.swap)
            drop_resource(objects[i]);
    if (gpu.image && !armed) {
        real_resource.Release(gpu.image);
        gpu.image = NULL;
    }
    SHUT();
}

static HRESULT WINAPI swap_resize(IDXGISwapChain4 *s, UINT n, UINT w, UINT h, DXGI_FORMAT f, UINT flags) {
    HRESULT hr = real_swap.ResizeBuffers(s, n, w, h, f, flags);
    if (SUCCEEDED(hr)) {
        forget_buffers();
        real_swap.GetDesc1(s, &swap_desc);
        say_number("frame12: swap chain width ", swap_desc.Width);
    }
    return hr;
}

static const Hook swap_hooks[] = {
    {SLOT(IDXGISwapChain4, Present), swap_present},
    {SLOT(IDXGISwapChain4, Present1), swap_present1},
    {SLOT(IDXGISwapChain4, GetBuffer), swap_buffer},
    {SLOT(IDXGISwapChain4, ResizeBuffers), swap_resize},
};

static void add_swap(void *p) {
    OPEN();
    IDXGISwapChain4 *s = p;
    PATCH(s, real_swap, swap_hooks);
    real_swap.GetDesc1(s, &swap_desc);
    say_number("frame12: swap chain width ", swap_desc.Width);
    SHUT();
}

static HRESULT WINAPI make_swap(IDXGIFactory2 *f, IUnknown *q, DXGI_SWAP_CHAIN_DESC *desc, IDXGISwapChain **out) {
    HRESULT hr = real_factory.CreateSwapChain(f, q, desc, out);
    if (MADE(out))
        add_swap(*out);
    return hr;
}

static HRESULT WINAPI make_swap_hwnd(IDXGIFactory2 *f, IUnknown *q, HWND w, const DXGI_SWAP_CHAIN_DESC1 *desc,
                                     const DXGI_SWAP_CHAIN_FULLSCREEN_DESC *full, IDXGIOutput *output,
                                     IDXGISwapChain1 **out) {
    HRESULT hr = real_factory.CreateSwapChainForHwnd(f, q, w, desc, full, output, out);
    if (MADE(out))
        add_swap(*out);
    return hr;
}

static const Hook factory_hooks[] = {
    {SLOT(IDXGIFactory2, CreateSwapChainForHwnd), make_swap_hwnd},
    {SLOT(IDXGIFactory2, CreateSwapChain), make_swap},
};
