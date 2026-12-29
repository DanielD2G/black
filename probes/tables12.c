// A table per range and per stage. Every quad has a different constant view.
// Check all 64 pixels of each cell, including the last cell of a partial row.
#include "pipeline12.h"
#include <dxgi1_5.h>
#include <stdio.h>
#include "textured12.h"
#include "dxil/tables.h"

#ifndef FRAMES
#define FRAMES 1
#endif
#ifndef RANGES
#define RANGES 16
#endif
enum { W = 512, H = 256, DRAWS = 2000, MIPS = 5, VIEWS = 256 * MIPS, BANK = 32768,
       RING = 1000000 - 3 * BANK, CB = 256, DATA = (DRAWS + 2) * CB };
static const UINT sizes[] = {4, 1, 2, 1, 6, 8, 24, 22, 39, 34, 19, 8, 8};
static D3D12_DESCRIPTOR_RANGE ranges[36];
static D3D12_ROOT_PARAMETER params[36];
static ID3D12DescriptorHeap *ring, *shelf, *samplers, *output;
static D3D12_CPU_DESCRIPTOR_HANDLE cpu, sources[VIEWS + DRAWS + 2], rtv;
static D3D12_GPU_DESCRIPTOR_HANDLE gpu, sampler;
static UINT step, starts[DRAWS][36], expected[DRAWS], copied;

static HRESULT heap(UINT type, UINT n, UINT visible, ID3D12DescriptorHeap **out) {
    D3D12_DESCRIPTOR_HEAP_DESC d = {type, n, visible, 0};
    return ID3D12Device_CreateDescriptorHeap(dev, &d, &IID_ID3D12DescriptorHeap, (void **)out);
}

static int signature(void) {
    for (UINT stage = 0; stage < 2; ++stage) {
        UINT reg[4] = {0};
        for (UINT t = 0; t < 18; ++t) {
            UINT i = stage * 18 + t;
            UINT kind = t < 5 ? 2 : t < 10 ? 0 : t == 10 ? 1 : 3;
            if (t < 13) {
                ranges[i] = (D3D12_DESCRIPTOR_RANGE){kind, sizes[t], reg[kind], 0, 0};
                reg[kind] += sizes[t];
            } else
                ranges[i] = (D3D12_DESCRIPTOR_RANGE){0, UINT_MAX, 0, t - 12, 0};
            params[i] = (D3D12_ROOT_PARAMETER){.DescriptorTable = {1, &ranges[i]},
                .ShaderVisibility = stage ? D3D12_SHADER_VISIBILITY_PIXEL : D3D12_SHADER_VISIBILITY_VERTEX};
        }
    }
    D3D12_ROOT_SIGNATURE_DESC d = {36, params, 0, NULL, D3D12_ROOT_SIGNATURE_FLAG_ALLOW_INPUT_ASSEMBLER_INPUT_LAYOUT};
    ID3DBlob *blob;
    return SUCCEEDED(D3D12SerializeRootSignature(&d, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) &&
        SUCCEEDED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                   &IID_ID3D12RootSignature, (void **)&desc.pRootSignature));
}

static UINT color(UINT view) {
    return 0xff000000 | ((view * 17 & 255) << 16) | (view / MIPS << 8) | (view % MIPS * 41);
}

static int textures(ID3D12Resource *upload, BYTE *memory) {
    D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC d = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 16, .Height = 16,
        .DepthOrArraySize = 1, .MipLevels = MIPS, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}};
    for (UINT i = 0; i < VIEWS; i += MIPS) {
        ID3D12Resource *texture;
        if (FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &d, D3D12_RESOURCE_STATE_COPY_DEST,
                                                        NULL, &IID_ID3D12Resource, (void **)&texture)))
            return 0;
        for (UINT m = 0; m < MIPS; ++m) {
            UINT n = 16 >> m, at = DATA + (i + m) * 4096;
            for (UINT y = 0; y < n; ++y)
                for (UINT x = 0; x < n; ++x)
                    ((UINT *)(memory + at + y * 256))[x] = color(i + m);
            D3D12_TEXTURE_COPY_LOCATION from = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                .PlacedFootprint = {at, {d.Format, n, n, 1, 256}}};
            D3D12_TEXTURE_COPY_LOCATION to = {.pResource = texture, .SubresourceIndex = m};
            ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
            D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = d.Format, .ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D,
                .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING, .Texture2D = {m, 1, 0, 0}};
            ID3D12Device_CreateShaderResourceView(dev, texture, &srv, sources[i + m]);
        }
        transition(list, texture, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    }
    return 1;
}

static void copy(UINT start, UINT n, UINT view, UINT stride) {
    D3D12_CPU_DESCRIPTOR_HANDLE src[39];
    for (UINT i = 0; i < n; ++i)
        src[i] = sources[stride ? (view + i * stride) % VIEWS : view];
    if (FRAMES > 1) copied += n;
    for (UINT i = 0; i < n; i += RANGES) {
        D3D12_CPU_DESCRIPTOR_HANDLE dst = {cpu.ptr + (start + i) * step};
        UINT count = n - i < RANGES ? n - i : RANGES;
        ID3D12Device_CopyDescriptors(dev, 1, &dst, &count, count, src + i, NULL, 0);
    }
}

static int dirty(UINT i, UINT t) {
#ifdef THREADS
    if (i % (DRAWS / THREADS) == 0) return 1;
#else
    if (!i) return 1;
#endif
    UINT p = i * 37 % 100;
    return t == 0 || t == 2 || t == 3 || (t == 1 && p < 82) || (t == 8 && p < 53) || (t == 4 && p < 37);
}

static UINT fill(UINT draw, UINT start) {
    for (UINT i = 0; i < 36; ++i) {
        UINT t = i % 18;
        if (t >= 11 || !dirty(draw, t)) continue;
        starts[draw][i] = start;
        if (t == 10) copy(start, sizes[t], VIEWS + DRAWS + 1, 0);
        else if (t < 5) copy(start, sizes[t], VIEWS + (t == 3 ? draw : DRAWS), 0);
        else copy(start, sizes[t], draw, 7);
        start += sizes[t];
    }
    return start;
}

static void draw(ID3D12GraphicsCommandList *list, UINT d) {
    for (UINT i = 0; i < 36; ++i) {
        UINT t = i % 18;
        if (!dirty(d, t)) continue;
        D3D12_GPU_DESCRIPTOR_HANDLE at = gpu;
        if (t < 11) at.ptr += starts[d][i] * step;
        else if (t < 13) at = sampler;
        else at.ptr += (RING + (t - 13) / 2 * BANK) * step;
        ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(list, i, at);
    }
    ID3D12GraphicsCommandList_DrawIndexedInstanced(list, 6, 1, 0, 0, 0);
}

static void prepare(ID3D12GraphicsCommandList *list, D3D12_INDEX_BUFFER_VIEW *index) {
    ID3D12DescriptorHeap *heaps[] = {ring, samplers};
    D3D12_VIEWPORT viewport = {0, 0, W, H, 0, 1};
    D3D12_RECT clip = {0, 0, W, H};
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 2, heaps);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(list, desc.pRootSignature);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(list, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
    ID3D12GraphicsCommandList_IASetIndexBuffer(list, index);
    ID3D12GraphicsCommandList_RSSetViewports(list, 1, &viewport);
    ID3D12GraphicsCommandList_RSSetScissorRects(list, 1, &clip);
    ID3D12GraphicsCommandList_OMSetRenderTargets(list, 1, &rtv, FALSE, NULL);
}

#ifdef THREADS
static ID3D12GraphicsCommandList *lists[THREADS];
static D3D12_INDEX_BUFFER_VIEW indices_view;

static DWORD WINAPI worker(void *arg) {
    UINT id = (UINT)(uintptr_t)arg, start = id * (RING / THREADS);
    prepare(lists[id], &indices_view);
    for (UINT i = id * (DRAWS / THREADS); i < (id + 1) * (DRAWS / THREADS); ++i) {
        start = fill(i, start);
        draw(lists[id], i);
    }
    return FAILED(ID3D12GraphicsCommandList_Close(lists[id]));
}

static int parallel(ID3D12PipelineState *pso, D3D12_INDEX_BUFFER_VIEW *index) {
    HANDLE threads[THREADS];
    indices_view = *index;
    for (UINT i = 0; i < THREADS; ++i) {
        ID3D12CommandAllocator *a;
        if (FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&a)) ||
            FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, a, pso, &IID_ID3D12GraphicsCommandList, (void **)&lists[i])))
            return 0;
        threads[i] = CreateThread(NULL, 0, worker, (void *)(uintptr_t)i, 0, NULL);
        if (!threads[i]) return 0;
    }
    for (UINT i = 0; i < THREADS; ++i) {
        DWORD status;
        if (WaitForSingleObject(threads[i], INFINITE) != WAIT_OBJECT_0 ||
            !GetExitCodeThread(threads[i], &status) || status) return 0;
    }
    ID3D12CommandQueue_ExecuteCommandLists(queue, THREADS, (ID3D12CommandList **)lists);
    return 1;
}
#else
static void record(UINT frame) {
    UINT start = frame % 2 * (RING / 2);
    LARGE_INTEGER a, b, c, hz;
    copied = 0;
    QueryPerformanceFrequency(&hz);
    QueryPerformanceCounter(&a);
    int split = frame * 3 + 2 < FRAMES;
    if (split)
        for (UINT i = 0; i < DRAWS; ++i) start = fill(i, start);
    QueryPerformanceCounter(&b);
    for (UINT i = 0; i < DRAWS; ++i) {
        if (!split) start = fill(i, start);
        draw(list, i);
    }
    QueryPerformanceCounter(&c);
    if (FRAMES > 1) {
        char line[160];
        sprintf(line, "frame %u descriptors %u copy_ns_per_descriptor %u %s_ns_per_draw %u", frame, copied,
                (UINT)((b.QuadPart - a.QuadPart) * 1000000000 / hz.QuadPart / copied), split ? "record" : "mixed",
                (UINT)((c.QuadPart - b.QuadPart) * 1000000000 / hz.QuadPart / DRAWS));
        OutputDebugStringA(line);
    }
}

#endif

#ifdef RAW
static int dispatch(ID3D12Resource *upload, ID3D12Resource *readback, void *memory) {
    enum { N = 180 };
    D3D12_ROOT_PARAMETER p[14];
    D3D12_DESCRIPTOR_RANGE r[14];
    for (UINT i = 0; i < 14; ++i) {
        r[i] = i == 0 ? (D3D12_DESCRIPTOR_RANGE){2, 14, 0, 0, 0} :
               i == 13 ? (D3D12_DESCRIPTOR_RANGE){0, UINT_MAX, 0, 100, 0} : ranges[i + 4];
        p[i] = (D3D12_ROOT_PARAMETER){.DescriptorTable = {1, &r[i]}};
    }
    ID3D12RootSignature *root;
    ID3DBlob *blob;
    D3D12_ROOT_SIGNATURE_DESC d = {14, p, 0, NULL, 0};
    if (FAILED(D3D12SerializeRootSignature(&d, D3D_ROOT_SIGNATURE_VERSION_1, &blob, NULL)) ||
        FAILED(ID3D12Device_CreateRootSignature(dev, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                                &IID_ID3D12RootSignature, (void **)&root))) return 0;
    D3D12_COMPUTE_PIPELINE_STATE_DESC cs = {.pRootSignature = root, .CS = {raw_cs, sizeof(raw_cs)}};
    ID3D12PipelineState *pipeline;
    ID3D12Resource *results;
    D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC buffer = {.Dimension = 1, .Width = N * 4, .Height = 1, .DepthOrArraySize = 1,
        .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        .Flags = D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS};
    if (FAILED(ID3D12Device_CreateComputePipelineState(dev, &cs, &IID_ID3D12PipelineState, (void **)&pipeline)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &buffer, D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
                                                    NULL, &IID_ID3D12Resource, (void **)&results)) ||
        !reset(pipeline)) return 0;
    D3D12_UNORDERED_ACCESS_VIEW_DESC uav = {.Format = DXGI_FORMAT_R32_TYPELESS, .ViewDimension = 1,
        .Buffer = {0, N, 0, 0, D3D12_BUFFER_UAV_FLAG_RAW}};
    ID3D12Device_CreateUnorderedAccessView(dev, results, NULL, &uav, cpu);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(list, 1, &ring);
    ID3D12GraphicsCommandList_SetComputeRootSignature(list, root);
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 6, gpu);
    D3D12_GPU_DESCRIPTOR_HANDLE bank = {gpu.ptr + (1000000 - N) * step};
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 13, bank);
    for (UINT i = 0; i < N; ++i) {
        D3D12_SHADER_RESOURCE_VIEW_DESC srv = {.Format = DXGI_FORMAT_R32_TYPELESS, .ViewDimension = 1,
            .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
            .Buffer = {DATA / 4 + 4 * i, 2, 0, D3D12_BUFFER_SRV_FLAG_RAW}};
        ((UINT *)memory)[DATA / 4 + 4 * i + 1] = 37 * i + 51;
        D3D12_CPU_DESCRIPTOR_HANDLE view = {cpu.ptr + (1000000 - N + i) * step};
        ID3D12Device_CreateShaderResourceView(dev, upload, &srv, view);
        copy(32 + i * 14 + 7, 1, VIEWS + i, 0);
        D3D12_GPU_DESCRIPTOR_HANDLE constants = {gpu.ptr + (32 + i * 14) * step};
        ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(list, 0, constants);
        ID3D12GraphicsCommandList_Dispatch(list, 1, 1, 1);
    }
    transition(list, results, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, readback, 0, results, 0, N * 4);
    void *out;
    if (!submit_frames(NULL, 0) || FAILED(ID3D12Resource_Map(readback, 0, NULL, &out))) return 0;
    for (UINT i = 0; i < N; ++i)
        if (((UINT *)out)[i] != 37 * i + 51) return 0;
    ID3D12Resource_Unmap(readback, 0, NULL);
    return 1;
}
#endif

uint64_t entry(void) {
    D3D12_COMMAND_QUEUE_DESC direct = {0};
    DXGI_SWAP_CHAIN_DESC1 display = {.Width = W, .Height = H, .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0},
        .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .BufferCount = 2, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD};
    IDXGIFactory2 *factory;
    IDXGISwapChain1 *base;
    IDXGISwapChain3 *swap;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)) ||
        FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(CreateDXGIFactory2(0, &IID_IDXGIFactory2, (void **)&factory)) ||
        FAILED(IDXGIFactory2_CreateSwapChainForHwnd(factory, (IUnknown *)queue, GetDesktopWindow(), &display, NULL, NULL,
                                                    &base)) ||
        FAILED(IDXGISwapChain1_QueryInterface(base, &IID_IDXGISwapChain3, (void **)&swap)))
        return 1;
    if (FAILED(heap(0, 1000000, 1, &ring)) || FAILED(heap(0, VIEWS + DRAWS + 2, 0, &shelf)) ||
        FAILED(heap(1, 2048, 1, &samplers)) || FAILED(heap(2, 1, 0, &output)) || !signature()) return 2;
    cpu = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(ring);
    gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(ring);
    sampler = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(samplers);
    rtv = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(output);
    step = ID3D12Device_GetDescriptorHandleIncrementSize(dev, 0);
    SIZE_T first = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(shelf).ptr;
    for (UINT i = 0; i <= VIEWS + DRAWS + 1; ++i) sources[i].ptr = first + i * step;
    D3D12_UNORDERED_ACCESS_VIEW_DESC null_view = {.Format = DXGI_FORMAT_R32_UINT,
        .ViewDimension = D3D12_UAV_DIMENSION_BUFFER, .Buffer.NumElements = 1};
    ID3D12Device_CreateUnorderedAccessView(dev, NULL, NULL, &null_view, sources[VIEWS + DRAWS + 1]);
    D3D12_SAMPLER_DESC point_desc = {.AddressU = 3, .AddressV = 3, .AddressW = 3, .MaxAnisotropy = 1,
                                      .ComparisonFunc = 1, .MaxLOD = 16};
    ID3D12Device_CreateSampler(dev, &point_desc, ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(samplers));
    desc.InputLayout = (D3D12_INPUT_LAYOUT_DESC){0};
    desc.RasterizerState.CullMode = D3D12_CULL_MODE_NONE;
    desc.VS = (D3D12_SHADER_BYTECODE){cell_vs, sizeof(cell_vs)};
#ifdef MANY
    desc.VS = (D3D12_SHADER_BYTECODE){many_vs, sizeof(many_vs)};
    desc.PS = (D3D12_SHADER_BYTECODE){many_ps, sizeof(many_ps)};
#elif defined(ARRAY)
    desc.PS = (D3D12_SHADER_BYTECODE){array_ps, sizeof(array_ps)};
#else
    desc.PS = (D3D12_SHADER_BYTECODE){plain_ps, sizeof(plain_ps)};
#endif
    ID3D12PipelineState *pso;
    if (FAILED(ID3D12Device_CreateGraphicsPipelineState(dev, &desc, &IID_ID3D12PipelineState, (void **)&pso))) return 3;
    ID3D12Resource *upload, *readback;
    void *memory;
    D3D12_HEAP_PROPERTIES host = {.Type = D3D12_HEAP_TYPE_READBACK};
    D3D12_RESOURCE_DESC buffer = {.Dimension = 1, .Width = W * H * 4, .Height = 1, .DepthOrArraySize = 1,
        .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(ID3D12Device_CreateCommandAllocator(dev, 0, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, 0, pool, NULL, &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &host, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&readback)) ||
        FAILED(upload_buffer(DATA + VIEWS * 4096, &upload)) || FAILED(ID3D12Resource_Map(upload, 0, NULL, &memory)) ||
        !textures(upload, memory)) return 4;
    UINT64 addr = ID3D12Resource_GetGPUVirtualAddress(upload);
#ifdef ARRAY
    for (UINT bank = 0; bank < 3; ++bank)
        for (UINT j = 0; j < BANK / 4; ++j)
            copy(RING + bank * BANK + 4 * j + 3, 1, bank * 101 + j, 1);
#elif !defined(MANY)
    UINT view = 0;
#endif
    for (UINT i = 0; i <= DRAWS; ++i) {
        D3D12_CONSTANT_BUFFER_VIEW_DESC cb = {addr + i * CB, CB};
        ID3D12Device_CreateConstantBufferView(dev, &cb, sources[VIEWS + i]);
        UINT *v = (UINT *)((BYTE *)memory + i * CB);
        if (i == DRAWS) {
            for (UINT k = 0; k < 4; ++k) v[k] = 11 + k;
            break;
        }
        v[0] = i % 64; v[1] = i / 64; v[2] = i; v[3] = 1;
#ifdef MANY
        UINT *extra = v;
        UINT a = 0x0e0d0c0bu * 12, b = 0;
#elif defined(ARRAY)
        UINT x = BANK / 4 - 1 - i, y = (i * 7) % (BANK / 4);
        v[4] = x * 4 + 3;
        v[5] = y * 4 + 3;
        UINT a = color(x % VIEWS), b = color((101 + y) % VIEWS);
        UINT extra[4] = {0};
#else
        UINT *extra = v;
        if (dirty(i, 8)) view = i % VIEWS;
        UINT a = color(view), b = color((view + 23 * 7) % VIEWS);
#endif
        for (UINT k = 0; k < 4; ++k)
            expected[i] |= (((a >> (8 * k)) + (b >> (8 * k)) + extra[k] + 11 + k) & 255) << (8 * k);
    }
    WORD *indices = (WORD *)((BYTE *)memory + (DRAWS + 1) * CB);
    const WORD quad[] = {0, 1, 2, 2, 1, 3};
    for (UINT i = 0; i < 6; ++i) indices[i] = quad[i];
    D3D12_INDEX_BUFFER_VIEW index = {addr + (DRAWS + 1) * CB, sizeof(quad), DXGI_FORMAT_R16_UINT};
    if (!submit_frames(NULL, 0)) return 5;
#ifdef RAW
    if (!dispatch(upload, readback, memory)) return 9;
#endif
    for (UINT f = 0; f < FRAMES; ++f) {
        ID3D12Resource *target;
        if (!reset(pso) || FAILED(IDXGISwapChain3_GetBuffer(swap, IDXGISwapChain3_GetCurrentBackBufferIndex(swap),
                                                            &IID_ID3D12Resource, (void **)&target))) return 6;
        ID3D12Device_CreateRenderTargetView(dev, target, NULL, rtv);
        transition(list, target, 0, D3D12_RESOURCE_STATE_RENDER_TARGET);
#ifdef THREADS
        if (!submit_frames(NULL, 0) || !parallel(pso, &index) || !reset(pso)) return 10;
#else
        prepare(list, &index);
        record(f);
#endif
        if (f + 1 == FRAMES) {
            transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_SOURCE);
            D3D12_TEXTURE_COPY_LOCATION from = {.pResource = target};
            D3D12_TEXTURE_COPY_LOCATION to = {.pResource = readback, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                .PlacedFootprint = {0, {display.Format, W, H, 1, W * 4}}};
            ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
            transition(list, target, D3D12_RESOURCE_STATE_COPY_SOURCE, 0);
        } else transition(list, target, D3D12_RESOURCE_STATE_RENDER_TARGET, 0);
        if (!submit_frames(swap, 0)) return 7;
        ID3D12Resource_Release(target);
    }
    if (FAILED(ID3D12Resource_Map(readback, 0, NULL, &memory))) return 8;
    UINT right = 0;
    for (UINT i = 0; i < DRAWS; ++i) {
        UINT good = 1;
        for (UINT y = 0; y < 8; ++y)
            for (UINT x = 0; x < 8; ++x)
                good &= ((UINT *)memory)[(i / 64 * 8 + y) * W + i % 64 * 8 + x] == expected[i];
        right += good;
    }
    return 0x12340000 | right;
}
