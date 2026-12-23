#pragma once

#ifdef BLACK_REMOTE_BLIT
#include <dxgi1_5.h>
#endif

#ifdef BLACK_VOLUME_SIDE
enum { W = BLACK_VOLUME_SIDE, H = BLACK_VOLUME_SIDE };
#elif defined(BLACK_SMALL_PLACED)
enum { W = 32, H = 32 };
#elif defined(BLACK_SAMPLE_LINE)
enum { W = 32, H = 1 };
#else
enum { W = 16, H = 8 };
#endif
enum { SIDE = 64, PITCH = 256, OFFSET = 512,
       VIEW_COUNT = sizeof(formats) / sizeof(formats[0]), VIEW_WIDTH = SIDE / VIEW_COUNT };
#ifndef BLACK_MIP
#define BLACK_MIP 0
#endif
#ifdef BLACK_VOLUME_SIDE
enum { SLICES = BLACK_VOLUME_SIDE };
#elif defined(BLACK_SAMPLE_VOLUME)
enum { SLICES = 2 };
#else
enum { SLICES = 1 };
#endif
_Static_assert((UINT)ROW_BYTES < PITCH && VIEW_WIDTH % W == 0 && SIDE % H == 0, "sample grid");
static void encode_row(BYTE *row, UINT y);
static int matches(UINT pixel, UINT view, UINT u, UINT v);
#ifdef BLACK_EMPTY_SRV
enum { EMPTY_BC1 = 1 };
#else
enum { EMPTY_BC1 = 0 };
#endif

static const float quad[][6] = {
    {-1, 1, 0, 1, 0, 0}, {1, 1, 0, 1, 1, 0}, {1, -1, 0, 1, 1, 1},
    {1, -1, 0, 1, 1, 1}, {-1, -1, 0, 1, 0, 1}, {-1, 1, 0, 1, 0, 0}};
static const D3D12_INPUT_ELEMENT_DESC layout[] = {
    {"POSITION", 0, DXGI_FORMAT_R32G32B32A32_FLOAT, 0, 0, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0},
    {"TEXCOORD", 0, DXGI_FORMAT_R32G32_FLOAT, 0, 16, D3D12_INPUT_CLASSIFICATION_PER_VERTEX_DATA, 0}};
static const D3D12_DESCRIPTOR_RANGE range = {D3D12_DESCRIPTOR_RANGE_TYPE_SRV, 1, 0, 0, 0};
static const D3D12_ROOT_PARAMETER table = {.ParameterType = D3D12_ROOT_PARAMETER_TYPE_DESCRIPTOR_TABLE,
    .DescriptorTable = {1, &range}, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_STATIC_SAMPLER_DESC point = {
#ifdef BLACK_SAMPLE_LINE
    .Filter = D3D12_FILTER_MIN_MAG_LINEAR_MIP_POINT,
    .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_BORDER,
#else
    .Filter = D3D12_FILTER_MIN_MAG_MIP_POINT, .MinLOD = BLACK_MIP,
    .AddressU = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .AddressV = D3D12_TEXTURE_ADDRESS_MODE_CLAMP,
#endif
    .AddressW = D3D12_TEXTURE_ADDRESS_MODE_CLAMP, .MaxAnisotropy = 1,
    .ComparisonFunc = D3D12_COMPARISON_FUNC_NEVER, .MaxLOD = 16, .ShaderVisibility = D3D12_SHADER_VISIBILITY_PIXEL};
static const D3D12_ROOT_SIGNATURE_DESC signature = {
    1, &table, 1, &point, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};

static int fill(ID3D12Resource *upload) {
    void *mapped;
    D3D12_RANGE none = {0, 0};
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, &mapped)))
        return 0;
    for (UINT i = 0; i < sizeof(quad); ++i)
        ((BYTE *)mapped)[i] = ((const BYTE *)quad)[i];
    for (UINT y = 0; y < ROWS * SLICES; ++y) {
        BYTE *row = (BYTE *)mapped + OFFSET + y * PITCH;
        encode_row(row, y);
        for (UINT i = ROW_BYTES; i < PITCH; ++i)
            row[i] = (BYTE)(0xa5 ^ i);
    }
    ID3D12Resource_Unmap(upload, 0, NULL);
    return 1;
}

static uint64_t verify(const UINT *pixels) {
    for (UINT y = 0; y < SIDE; ++y) {
        for (UINT x = 0; x < SIDE; ++x) {
            UINT view = x / VIEW_WIDTH;
            UINT u = (x % VIEW_WIDTH) * W / VIEW_WIDTH, v = y * H / SIDE;
            UINT pixel = pixels[y * SIDE + x];
#if defined(BLACK_VOLUME_BAD_DIM) || defined(BLACK_LINE_2D_SHADER) || defined(BLACK_LINE_2D_VIEW)
            // The view and the shader disagree about the dimension. The draw goes on, but
            // Direct3D does not say what it samples.
            (void)pixel, (void)u, (void)v, (void)view;
            continue;
#endif
            // A zeroed BC1 block selects its first RGB565 endpoint, with alpha 1.
            if (EMPTY_BC1 ? pixel != 0xff000000u : !matches(pixel, view, u, v))
                return (0xeeull << 56) | ((uint64_t)y << 40) | ((uint64_t)x << 32) | pixel;
        }
    }
    return tag | (SIDE * SIDE);
}

static HRESULT resource(ID3D12Device *dev, D3D12_HEAP_TYPE type, const D3D12_RESOURCE_DESC *info,
                        D3D12_RESOURCE_STATES state, ID3D12Resource **out) {
    D3D12_HEAP_PROPERTIES heap = {.Type = type, .CreationNodeMask = 1, .VisibleNodeMask = 1};
    return ID3D12Device_CreateCommittedResource(dev, &heap, D3D12_HEAP_FLAG_NONE, info, state, NULL,
                                              &IID_ID3D12Resource, (void **)out);
}

uint64_t entry(void) {
    ID3D12Device *dev;
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
    for (UINT i = 0; i <= VIEW_COUNT; ++i) {
        DXGI_FORMAT format = i == VIEW_COUNT ? source_format : formats[i];
        D3D12_FEATURE_DATA_FORMAT_SUPPORT info = {.Format = format};
        UINT required = SLICES == 1 ? D3D12_FORMAT_SUPPORT1_TEXTURE2D : D3D12_FORMAT_SUPPORT1_TEXTURE3D;
        if (format != source_format)
            required |= D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE;
        if (FAILED(ID3D12Device_CheckFeatureSupport(dev, D3D12_FEATURE_FORMAT_SUPPORT, &info, sizeof(info))) ||
            (info.Support1 & required) != required)
            return tag | format;
    }
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)))
        return 2;
    ID3D12Resource *target, *texture, *upload, *readback;
    D3D12_RESOURCE_DESC tex = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = SIDE,
        .Height = SIDE, .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R8G8B8A8_UNORM,
        .SampleDesc = {1, 0}, .Flags = D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET};
#ifdef BLACK_REMOTE_BLIT
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *swap;
    DXGI_SWAP_CHAIN_DESC1 display = {.Width = SIDE, .Height = SIDE, .Format = tex.Format,
        .SampleDesc = {1, 0}, .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2,
        .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    if (FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(),
                                                    &display, NULL, NULL, &swap)) ||
        FAILED(IDXGISwapChain1_GetBuffer(swap, 0, &IID_ID3D12Resource, (void **)&target)))
        return 3;
#else
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &tex, D3D12_RESOURCE_STATE_RENDER_TARGET, &target)))
        return 3;
#endif
    tex.Width = W << BLACK_MIP;
    tex.Height = H << BLACK_MIP;
    tex.MipLevels = BLACK_MIP + 1;
    tex.Dimension = SLICES == 1 ? D3D12_RESOURCE_DIMENSION_TEXTURE2D : D3D12_RESOURCE_DIMENSION_TEXTURE3D;
#if defined(BLACK_SAMPLE_LINE) && !defined(BLACK_LINE_2D_VIEW)
    tex.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE1D;
    tex.Height = 1;
    if (BLACK_MIP)
        ++tex.MipLevels;
#endif
    tex.DepthOrArraySize = SLICES;
    tex.Format = source_format;
#ifdef BLACK_UAV_MIP
    tex.Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS;
#elif defined(BLACK_SIMULTANEOUS)
    tex.Flags = D3D12_RESOURCE_FLAG_ALLOW_SIMULTANEOUS_ACCESS;
#else
    tex.Flags = D3D12_RESOURCE_FLAG_NONE;
    if (source_format == DXGI_FORMAT_R8_TYPELESS) {
        tex.Alignment = D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT;
        D3D12_RESOURCE_DESC invalid = tex;
        invalid.Width = invalid.Height = 512;
        ID3D12Resource *bad = (ID3D12Resource *)1;
        if (resource(dev, D3D12_HEAP_TYPE_DEFAULT, &invalid, D3D12_RESOURCE_STATE_COPY_DEST, &bad)
                != E_INVALIDARG || bad)
            return 15;
    }
#endif
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT placed;
    UINT rows;
    UINT64 row_size, total;
    ID3D12Device_GetCopyableFootprints(dev, &tex, BLACK_MIP, 1, OFFSET, &placed, &rows, &row_size, &total);
    if (rows != ROWS || row_size != ROW_BYTES || total != (ROWS * SLICES - 1) * PITCH + ROW_BYTES ||
        placed.Offset != OFFSET ||
        placed.Footprint.Format != tex.Format || placed.Footprint.Width != W || placed.Footprint.Height != H ||
        placed.Footprint.Depth != SLICES || placed.Footprint.RowPitch != PITCH)
        return 4;
    if (EMPTY_BC1) {
        if (source_format != DXGI_FORMAT_BC1_TYPELESS)
            return 16;
        tex.Width = 2048;
        tex.Height = 516;
    }
#ifdef BLACK_SMALL_PLACED
    tex.Alignment = D3D12_SMALL_RESOURCE_PLACEMENT_ALIGNMENT;
    D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &tex);
    ID3D12Heap *storage;
    D3D12_HEAP_DESC backing = {.SizeInBytes = 65536, .Properties.Type = D3D12_HEAP_TYPE_DEFAULT,
        .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
    if (info.Alignment != tex.Alignment || info.SizeInBytes < 4096 ||
        FAILED(ID3D12Device_CreateHeap(dev, &backing, &IID_ID3D12Heap, (void **)&storage)) ||
        FAILED(ID3D12Device_CreatePlacedResource(dev, storage, 4096, &tex, D3D12_RESOURCE_STATE_COPY_DEST,
                                                NULL, &IID_ID3D12Resource, (void **)&texture)))
        return 5;
#else
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_DEFAULT, &tex, D3D12_RESOURCE_STATE_COPY_DEST, &texture)))
        return 5;
#endif
#ifdef BLACK_SIMULTANEOUS
    if (ID3D12Resource_GetDesc(texture).Flags != tex.Flags)
        return 18;
#endif
    D3D12_RESOURCE_DESC buf = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = OFFSET + ROWS * SLICES * PITCH,
        .Height = 1, .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0},
        .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_UPLOAD, &buf, D3D12_RESOURCE_STATE_GENERIC_READ, &upload)) ||
        !fill(upload))
        return 6;
    // Verify exact compressed bytes in addition to sampled colors, including
    // edge blocks and bits that a decode/encode round trip could discard.
#ifdef BLACK_REMOTE_BLIT
    const int check_blocks = 0;
#else
    const int check_blocks = (UINT)ROWS < (UINT)H && !EMPTY_BC1;
#endif
    buf.Width = SIDE * PITCH + (check_blocks ? ROWS * SLICES * PITCH : 0);
    if (FAILED(resource(dev, D3D12_HEAP_TYPE_READBACK, &buf, D3D12_RESOURCE_STATE_COPY_DEST, &readback)))
        return 7;
    ID3D12DescriptorHeap *rt_heap, *views;
    D3D12_DESCRIPTOR_HEAP_DESC heap = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_RTV, .NumDescriptors = 1};
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&rt_heap)))
        return 8;
    D3D12_CPU_DESCRIPTOR_HANDLE rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(rt_heap);
    ID3D12Device_CreateRenderTargetView(dev, target, NULL, rtv);
    heap.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV;
    heap.Flags = D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE;
    heap.NumDescriptors = VIEW_COUNT;
    if (FAILED(ID3D12Device_CreateDescriptorHeap(dev, &heap, &IID_ID3D12DescriptorHeap, (void **)&views)))
        return 9;
    UINT step = ID3D12Device_GetDescriptorHandleIncrementSize(dev, heap.Type);
    D3D12_CPU_DESCRIPTOR_HANDLE handle = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
    for (UINT i = 0; i < VIEW_COUNT; ++i) {
        D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = formats[i],
            .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
        if (tex.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE1D) {
            srv.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE1D;
            srv.Texture1D.MipLevels = tex.MipLevels;
        } else if (SLICES == 1) {
            srv.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
            srv.Texture2D.MipLevels = tex.MipLevels;
        } else {
            srv.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE3D;
            srv.Texture3D.MipLevels = 1;
        }
        ID3D12Device_CreateShaderResourceView(dev, texture, &srv, handle);
        handle.ptr += step;
    }
    ID3DBlob *blob;
    ID3D12RootSignature *root;
    ID3D12PipelineState *pso;
    if (FAILED(D3D12SerializeRootSignature(&signature, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob),
                                                ID3D10Blob_GetBufferSize(blob), &IID_ID3D12RootSignature,
                                                (void **)&root)))
        return 10;
    ID3D10Blob_Release(blob);
    desc.pRootSignature = root;
    desc.VS = (D3D12_SHADER_BYTECODE){blit_vs, sizeof(blit_vs)};
#if defined(BLACK_SAMPLE_VOLUME) && !defined(BLACK_VOLUME_BAD_DIM)
    desc.PS = (D3D12_SHADER_BYTECODE){volume_ps, sizeof(volume_ps)};
#elif defined(BLACK_SAMPLE_LINE) && !defined(BLACK_LINE_2D_SHADER)
#if BLACK_MIP
    desc.PS = (D3D12_SHADER_BYTECODE){line_gradient_ps, sizeof(line_gradient_ps)};
#else
    desc.PS = (D3D12_SHADER_BYTECODE){line_ps, sizeof(line_ps)};
#endif
#else
    desc.PS = (D3D12_SHADER_BYTECODE){blit_ps, sizeof(blit_ps)};
#endif
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){layout, 2};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pso)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, pso,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)))
        return 11;

    D3D12_TEXTURE_COPY_LOCATION src = {.pResource = upload,
        .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT, .PlacedFootprint = placed};
    D3D12_TEXTURE_COPY_LOCATION dst = {.pResource = texture, .SubresourceIndex = BLACK_MIP};
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    UINT64 serial = 1;
    if (!EMPTY_BC1)
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &dst, 0, 0, 0, &src, NULL);
#ifdef BLACK_SIMULTANEOUS
    // ALLOW_SIMULTANEOUS_ACCESS decays to COMMON after execution. The next draw promotes it.
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 19;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, serial)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL)) ||
        ID3D12Fence_GetCompletedValue(fence) != serial ||
        FAILED(ID3D12CommandAllocator_Reset(pool)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, pool, pso)))
        return 20;
    ++serial;
#else
    transition(list, texture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
#endif
    D3D12_VERTEX_BUFFER_VIEW vb = {ID3D12Resource_GetGPUVirtualAddress(upload), sizeof(quad), sizeof(quad[0])};
#ifdef BLACK_REMOTE_BLIT
    transition(list, target, D3D12_RESOURCE_STATE_PRESENT, D3D12_RESOURCE_STATE_RENDER_TARGET);
    D3D12_RECT scissor = {0, 0, INT32_MAX, INT32_MAX};
#else
    D3D12_RECT scissor = {0, 0, SIDE, SIDE};
#endif
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, root);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &views);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetVertexBuffers(list, 0, 1, &vb);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
#ifndef BLACK_REMOTE_BLIT
    const FLOAT clear[4] = {1, 0, 1, 0};
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, clear, 0, NULL);
#endif
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &scissor);
    D3D12_GPU_DESCRIPTOR_HANDLE binding = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(views);
    for (UINT i = 0; i < VIEW_COUNT; ++i) {
        D3D12_VIEWPORT vp = {i * VIEW_WIDTH, 0, VIEW_WIDTH, SIDE, 0, 1};
        ID3D12GraphicsCommandList_RSSetViewports(list, 1, &vp);
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, 0, binding);
        ID3D12GraphicsCommandList_DrawInstanced(list, 6, 1, 0, 0);
        binding.ptr += step;
    }
    transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
    D3D12_TEXTURE_COPY_LOCATION from = {.pResource = target};
    D3D12_TEXTURE_COPY_LOCATION to = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {DXGI_FORMAT_R8G8B8A8_UNORM, SIDE, SIDE, 1, PITCH}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    if (check_blocks) {
        transition(list, texture, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE, D3D12_RESOURCE_STATE_COPY_SOURCE);
        to.PlacedFootprint = placed;
        to.PlacedFootprint.Offset = SIDE * PITCH;
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &dst, NULL);
    }
#ifdef BLACK_REMOTE_BLIT
    transition(list, target, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_PRESENT);
#endif
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 12;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
#ifdef BLACK_REMOTE_BLIT
    if (FAILED(IDXGISwapChain1_Present(swap, 1, 0)))
        return 17;
#endif
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, serial)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL)) ||
        ID3D12Fence_GetCompletedValue(fence) != serial)
        return 13;
    const D3D12_RANGE read = {0, buf.Width}, none = {0, 0};
    void *mapped;
    if (FAILED(ID3D12Resource_Map(readback, 0, &read, &mapped)))
        return 14;
    uint64_t result = verify(mapped);
    if (check_blocks) {
        for (UINT y = 0; y < ROWS * SLICES; ++y) {
            UINT64 row[PITCH / sizeof(UINT64)];
            encode_row((BYTE *)row, y);
            const BYTE *actual = (const BYTE *)mapped + (SIDE + y) * PITCH;
            for (UINT b = 0; b < ROW_BYTES; ++b)
                if (actual[b] != ((const BYTE *)row)[b])
                    return 0xeb000000 | (y << 8) | b;
        }
    }
    ID3D12Resource_Unmap(readback, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12PipelineState_Release(pso);
    ID3D12RootSignature_Release(root);
    ID3D12DescriptorHeap_Release(views);
    ID3D12DescriptorHeap_Release(rt_heap);
    ID3D12Resource_Release(texture);
    ID3D12Resource_Release(target);
#ifdef BLACK_REMOTE_BLIT
    IDXGISwapChain1_Release(swap);
    IDXGIFactory2_Release(factory);
#endif
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(readback);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    ID3D12Device_Release(dev);
    return result;
}
