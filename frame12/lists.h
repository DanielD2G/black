// The methods of a command list. Each one notes its arguments while a frame
// is being recorded and always goes on to the real method.
#pragma once
#include "state.h"

typedef ID3D12GraphicsCommandList4 List;
static ID3D12GraphicsCommandList4Vtbl real_list;

static u32 unknown;

static u32 idof(const void *p) {
    Obj *o = find(p);
    if (!o) {
        if (p && !unknown++)
            say("frame12: the frame uses an object that was created in a way this does not follow\n");
        return 0;
    }
    o->used = 1;
    return o->id;
}

// Returns with the lock held when there is something to fill in.
static u32 *note(List *l, u32 op, size_t bytes) {
    if (!armed)
        return NULL;
    EnterCriticalSection(&lock);
    return event(op, idof(l), bytes);
}
#define DONE() LeaveCriticalSection(&lock)

static void refuse(const char *what) {
    if (!armed)
        return;
    EnterCriticalSection(&lock);
    ++unsupported;
    char line[96] = "frame12: not recorded: ";
    u32 n = 23;
    while (*what && n < sizeof(line) - 2)
        line[n++] = *what++;
    line[n] = '\n';
    say(line);
    LeaveCriticalSection(&lock);
}

static void image_before_present(List *l, u32 n, const D3D12_RESOURCE_BARRIER *b);

static HRESULT WINAPI list_close(List *l) {
    if (note(l, L_CLOSE, 0))
        DONE();
    return real_list.Close(l);
}

static HRESULT WINAPI list_reset(List *l, ID3D12CommandAllocator *a, ID3D12PipelineState *p) {
    HRESULT hr = real_list.Reset(l, a, p);
    if (FAILED(hr))
        return hr;
    EnterCriticalSection(&lock);
    Obj *o = find(l);
    if (o)
        o->barriers.n = 0, o->reset = 0;
    if (armed) {
        u32 *w = event(L_RESET, idof(l), 8);
        w[0] = idof(a);
        w[1] = idof(p);
        if (o)
            o->reset = sequence;
    }
    LeaveCriticalSection(&lock);
    return hr;
}

static void WINAPI list_clear_state(List *l, ID3D12PipelineState *p) {
    u32 *w = note(l, L_CLEAR_STATE, 4);
    if (w) {
        w[0] = idof(p);
        DONE();
    }
    real_list.ClearState(l, p);
}

static void WINAPI list_draw(List *l, UINT a, UINT b, UINT c, UINT d) {
    u32 *w = note(l, L_DRAW, 16);
    if (w) {
        w[0] = a, w[1] = b, w[2] = c, w[3] = d;
        DONE();
    }
    real_list.DrawInstanced(l, a, b, c, d);
}

static void WINAPI list_draw_indexed(List *l, UINT a, UINT b, UINT c, INT d, UINT e) {
    u32 *w = note(l, L_DRAW_INDEXED, 20);
    if (w) {
        w[0] = a, w[1] = b, w[2] = c, w[3] = (u32)d, w[4] = e;
        DONE();
    }
    real_list.DrawIndexedInstanced(l, a, b, c, d, e);
}

static void WINAPI list_dispatch(List *l, UINT a, UINT b, UINT c) {
    u32 *w = note(l, L_DISPATCH, 12);
    if (w) {
        w[0] = a, w[1] = b, w[2] = c;
        DONE();
    }
    real_list.Dispatch(l, a, b, c);
}

static void WINAPI list_copy_buffer(List *l, ID3D12Resource *d, UINT64 to, ID3D12Resource *s, UINT64 from, UINT64 n) {
    u32 *w = note(l, L_COPY_BUFFER, 32);
    if (w) {
        w[0] = idof(d), w[1] = idof(s);
        u64 *v = (u64 *)(w + 2);
        v[0] = to, v[1] = from, v[2] = n;
        DONE();
    }
    real_list.CopyBufferRegion(l, d, to, s, from, n);
}

static Place place(const D3D12_TEXTURE_COPY_LOCATION *p) {
    Place out = {.res = idof(p->pResource), .kind = p->Type};
    if (p->Type == D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT)
        out.placed = p->PlacedFootprint;
    else
        out.sub = p->SubresourceIndex;
    return out;
}

static void WINAPI list_copy_texture(List *l, const D3D12_TEXTURE_COPY_LOCATION *d, UINT x, UINT y, UINT z,
                                     const D3D12_TEXTURE_COPY_LOCATION *s, const D3D12_BOX *box) {
    u32 *w = note(l, L_COPY_TEXTURE, 2 * sizeof(Place) + 40);
    if (w) {
        Place *p = (Place *)w;
        p[0] = place(d);
        p[1] = place(s);
        w = (u32 *)(p + 2);
        w[0] = x, w[1] = y, w[2] = z, w[3] = box != NULL;
        if (box)
            memcpy(w + 4, box, 24);
        DONE();
    }
    real_list.CopyTextureRegion(l, d, x, y, z, s, box);
}

static void WINAPI list_copy_resource(List *l, ID3D12Resource *d, ID3D12Resource *s) {
    u32 *w = note(l, L_COPY_RESOURCE, 8);
    if (w) {
        w[0] = idof(d), w[1] = idof(s);
        DONE();
    }
    real_list.CopyResource(l, d, s);
}

static void WINAPI list_copy_tiles(List *l, ID3D12Resource *a, const D3D12_TILED_RESOURCE_COORDINATE *b,
                                   const D3D12_TILE_REGION_SIZE *c, ID3D12Resource *d, UINT64 e,
                                   D3D12_TILE_COPY_FLAGS f) {
    refuse("CopyTiles");
    real_list.CopyTiles(l, a, b, c, d, e, f);
}

static void WINAPI list_resolve(List *l, ID3D12Resource *d, UINT ds, ID3D12Resource *s, UINT ss, DXGI_FORMAT f) {
    u32 *w = note(l, L_RESOLVE, 20);
    if (w) {
        w[0] = idof(d), w[1] = ds, w[2] = idof(s), w[3] = ss, w[4] = f;
        DONE();
    }
    real_list.ResolveSubresource(l, d, ds, s, ss, f);
}

static void WINAPI list_topology(List *l, D3D12_PRIMITIVE_TOPOLOGY t) {
    u32 *w = note(l, L_TOPOLOGY, 4);
    if (w) {
        w[0] = t;
        DONE();
    }
    real_list.IASetPrimitiveTopology(l, t);
}

static void WINAPI list_viewports(List *l, UINT n, const D3D12_VIEWPORT *v) {
    u32 *w = note(l, L_VIEWPORTS, 4 + n * sizeof(*v));
    if (w) {
        w[0] = n;
        if (n)
            memcpy(w + 1, v, n * sizeof(*v));
        DONE();
    }
    real_list.RSSetViewports(l, n, v);
}

static void WINAPI list_scissors(List *l, UINT n, const D3D12_RECT *v) {
    u32 *w = note(l, L_SCISSORS, 4 + n * sizeof(*v));
    if (w) {
        w[0] = n;
        if (n)
            memcpy(w + 1, v, n * sizeof(*v));
        DONE();
    }
    real_list.RSSetScissorRects(l, n, v);
}

static void WINAPI list_blend(List *l, const FLOAT f[4]) {
    u32 *w = note(l, L_BLEND, 20);
    if (w) {
        w[0] = f != NULL;
        if (f)
            memcpy(w + 1, f, 16);
        DONE();
    }
    real_list.OMSetBlendFactor(l, f);
}

static void WINAPI list_stencil(List *l, UINT v) {
    u32 *w = note(l, L_STENCIL, 4);
    if (w) {
        w[0] = v;
        DONE();
    }
    real_list.OMSetStencilRef(l, v);
}

static void WINAPI list_pipeline(List *l, ID3D12PipelineState *p) {
    u32 *w = note(l, L_PIPELINE, 4);
    if (w) {
        w[0] = idof(p);
        DONE();
    }
    real_list.SetPipelineState(l, p);
}

static void WINAPI list_barrier(List *l, UINT n, const D3D12_RESOURCE_BARRIER *b) {
    EnterCriticalSection(&lock);
    Obj *o = find(l);
    Barrier *w = armed ? event(L_BARRIER, idof(l), 8 + n * sizeof(Barrier)) : NULL;
    if (w)
        *(u32 *)w = n, w = (Barrier *)((u32 *)w + 2);
    for (u32 i = 0; i < n; ++i) {
        u32 kind = b[i].Type | (u32)b[i].Flags << 8;
        Barrier r = {.kind = kind};
        if (b[i].Type == D3D12_RESOURCE_BARRIER_TYPE_TRANSITION)
            r = (Barrier){kind, idof(b[i].Transition.pResource), b[i].Transition.Subresource, 0,
                          b[i].Transition.StateBefore, b[i].Transition.StateAfter};
        else if (b[i].Type == D3D12_RESOURCE_BARRIER_TYPE_ALIASING)
            r.res = idof(b[i].Aliasing.pResourceBefore), r.second = idof(b[i].Aliasing.pResourceAfter);
        else
            r.res = idof(b[i].UAV.pResource);
        if (w)
            w[i] = r;
        // The state changes when the list runs.
        if (o && b[i].Type != D3D12_RESOURCE_BARRIER_TYPE_UAV && !(b[i].Flags & 1))
            put(&o->barriers, &r, sizeof(r));
    }
    LeaveCriticalSection(&lock);
    if (armed)
        image_before_present(l, n, b);
    real_list.ResourceBarrier(l, n, b);
}

static void WINAPI list_bundle(List *l, ID3D12GraphicsCommandList *b) {
    u32 *w = note(l, L_BUNDLE, 4);
    if (w) {
        w[0] = idof(b);
        DONE();
    }
    real_list.ExecuteBundle(l, b);
}

static void WINAPI list_heaps(List *l, UINT n, ID3D12DescriptorHeap *const *h) {
    u32 *w = note(l, L_HEAPS, 4 + n * 4);
    if (w) {
        w[0] = n;
        for (u32 i = 0; i < n; ++i)
            w[i + 1] = idof(h[i]);
        DONE();
    }
    real_list.SetDescriptorHeaps(l, n, h);
}

#define ROOT(name, method, op)                                                                                         \
    static void WINAPI name(List *l, ID3D12RootSignature *r) {                                                         \
        u32 *w = note(l, op, 4);                                                                                       \
        if (w) {                                                                                                       \
            w[0] = idof(r);                                                                                            \
            DONE();                                                                                                    \
        }                                                                                                              \
        real_list.method(l, r);                                                                                        \
    }
ROOT(list_c_root, SetComputeRootSignature, L_C_ROOT)
ROOT(list_g_root, SetGraphicsRootSignature, L_G_ROOT)

#define TABLE(name, method, op)                                                                                        \
    static void WINAPI name(List *l, UINT i, D3D12_GPU_DESCRIPTOR_HANDLE h) {                                          \
        u32 *w = note(l, op, 12);                                                                                      \
        if (w) {                                                                                                       \
            Slot s = slot_of(h.ptr, 1);                                                                                \
            w[0] = i, w[1] = s.heap, w[2] = s.index;                                                                   \
            DONE();                                                                                                    \
        }                                                                                                              \
        real_list.method(l, i, h);                                                                                     \
    }
TABLE(list_c_table, SetComputeRootDescriptorTable, L_C_TABLE)
TABLE(list_g_table, SetGraphicsRootDescriptorTable, L_G_TABLE)

#define CONSTANT(name, method, op)                                                                                        \
    static void WINAPI name(List *l, UINT i, UINT v, UINT at) {                                                        \
        u32 *w = note(l, op, 12);                                                                                      \
        if (w) {                                                                                                       \
            w[0] = i, w[1] = v, w[2] = at;                                                                             \
            DONE();                                                                                                    \
        }                                                                                                              \
        real_list.method(l, i, v, at);                                                                                 \
    }
CONSTANT(list_c_const, SetComputeRoot32BitConstant, L_C_CONST)
CONSTANT(list_g_const, SetGraphicsRoot32BitConstant, L_G_CONST)

#define CONSTS(name, method, op)                                                                                       \
    static void WINAPI name(List *l, UINT i, UINT n, const void *p, UINT at) {                                         \
        u32 *w = note(l, op, 12 + n * 4);                                                                              \
        if (w) {                                                                                                       \
            w[0] = i, w[1] = n, w[2] = at;                                                                             \
            memcpy(w + 3, p, n * 4);                                                                                   \
            DONE();                                                                                                    \
        }                                                                                                              \
        real_list.method(l, i, n, p, at);                                                                              \
    }
CONSTS(list_c_consts, SetComputeRoot32BitConstants, L_C_CONSTS)
CONSTS(list_g_consts, SetGraphicsRoot32BitConstants, L_G_CONSTS)

#define ADDRESS(name, method, op)                                                                                      \
    static void WINAPI name(List *l, UINT i, D3D12_GPU_VIRTUAL_ADDRESS a) {                                            \
        u32 *w = note(l, op, 8 + sizeof(Address));                                                                     \
        if (w) {                                                                                                       \
            w[0] = i;                                                                                                  \
            *(Address *)(w + 2) = address_of(a);                                                                       \
            DONE();                                                                                                    \
        }                                                                                                              \
        real_list.method(l, i, a);                                                                                     \
    }
ADDRESS(list_c_cbv, SetComputeRootConstantBufferView, L_C_CBV)
ADDRESS(list_g_cbv, SetGraphicsRootConstantBufferView, L_G_CBV)
ADDRESS(list_c_srv, SetComputeRootShaderResourceView, L_C_SRV)
ADDRESS(list_g_srv, SetGraphicsRootShaderResourceView, L_G_SRV)
ADDRESS(list_c_uav, SetComputeRootUnorderedAccessView, L_C_UAV)
ADDRESS(list_g_uav, SetGraphicsRootUnorderedAccessView, L_G_UAV)

static void WINAPI list_index(List *l, const D3D12_INDEX_BUFFER_VIEW *v) {
    u32 *w = note(l, L_INDEX, 16 + sizeof(Address));
    if (w) {
        w[0] = v != NULL;
        if (v) {
            w[1] = v->SizeInBytes, w[2] = v->Format;
            *(Address *)(w + 4) = address_of(v->BufferLocation);
        }
        DONE();
    }
    real_list.IASetIndexBuffer(l, v);
}

static void WINAPI list_vertex(List *l, UINT first, UINT n, const D3D12_VERTEX_BUFFER_VIEW *v) {
    u32 *w = note(l, L_VERTEX, 16 + n * 24);
    if (w) {
        w[0] = first, w[1] = n, w[2] = v != NULL;
        for (u32 i = 0; v && i < n; ++i) {
            u32 *e = w + 4 + i * 6;
            *(Address *)e = address_of(v[i].BufferLocation);
            e[4] = v[i].SizeInBytes, e[5] = v[i].StrideInBytes;
        }
        DONE();
    }
    real_list.IASetVertexBuffers(l, first, n, v);
}

static void WINAPI list_output(List *l, UINT first, UINT n, const D3D12_STREAM_OUTPUT_BUFFER_VIEW *v) {
    if (n)
        refuse("SOSetTargets");
    real_list.SOSetTargets(l, first, n, v);
}

static void WINAPI list_targets(List *l, UINT n, const D3D12_CPU_DESCRIPTOR_HANDLE *h, WINBOOL single,
                                const D3D12_CPU_DESCRIPTOR_HANDLE *d) {
    u32 count = single && n ? 1 : n;
    u32 *w = note(l, L_TARGETS, 16 + (count + 1) * 8);
    if (w) {
        w[0] = n, w[1] = single != 0, w[2] = d != NULL, w[3] = count;
        Slot *s = (Slot *)(w + 4);
        for (u32 i = 0; i < count; ++i)
            s[i] = slot_of(h[i].ptr, 0);
        if (d)
            s[count] = slot_of(d->ptr, 0);
        DONE();
    }
    real_list.OMSetRenderTargets(l, n, h, single, d);
}

static void WINAPI list_clear_dsv(List *l, D3D12_CPU_DESCRIPTOR_HANDLE h, D3D12_CLEAR_FLAGS f, FLOAT z, UINT8 s, UINT n,
                                  const D3D12_RECT *r) {
    u32 *w = note(l, L_CLEAR_DSV, 24 + n * 16);
    if (w) {
        *(Slot *)w = slot_of(h.ptr, 0);
        w[2] = f, w[4] = s, w[5] = n;
        memcpy(w + 3, &z, 4);
        if (n)
            memcpy(w + 6, r, n * 16);
        DONE();
    }
    real_list.ClearDepthStencilView(l, h, f, z, s, n, r);
}

static void WINAPI list_clear_rtv(List *l, D3D12_CPU_DESCRIPTOR_HANDLE h, const FLOAT c[4], UINT n, const D3D12_RECT *r) {
    u32 *w = note(l, L_CLEAR_RTV, 28 + n * 16);
    if (w) {
        *(Slot *)w = slot_of(h.ptr, 0);
        memcpy(w + 2, c, 16);
        w[6] = n;
        if (n)
            memcpy(w + 7, r, n * 16);
        DONE();
    }
    real_list.ClearRenderTargetView(l, h, c, n, r);
}

#define CLEAR(name, method, op, type)                                                                                  \
    static void WINAPI name(List *l, D3D12_GPU_DESCRIPTOR_HANDLE g, D3D12_CPU_DESCRIPTOR_HANDLE h, ID3D12Resource *o,   \
                            const type v[4], UINT n, const D3D12_RECT *r) {                                            \
        u32 *w = note(l, op, 40 + n * 16);                                                                             \
        if (w) {                                                                                                       \
            ((Slot *)w)[0] = slot_of(g.ptr, 1);                                                                        \
            ((Slot *)w)[1] = slot_of(h.ptr, 0);                                                                        \
            w[4] = idof(o), w[5] = n;                                                                                  \
            memcpy(w + 6, v, 16);                                                                                      \
            if (n)                                                                                                     \
                memcpy(w + 10, r, n * 16);                                                                             \
            DONE();                                                                                                    \
        }                                                                                                              \
        real_list.method(l, g, h, o, v, n, r);                                                                         \
    }
CLEAR(list_clear_uint, ClearUnorderedAccessViewUint, L_CLEAR_UAV_UINT, UINT)
CLEAR(list_clear_float, ClearUnorderedAccessViewFloat, L_CLEAR_UAV_FLOAT, float)

static void WINAPI list_discard(List *l, ID3D12Resource *o, const D3D12_DISCARD_REGION *r) {
    u32 rects = r ? r->NumRects : 0;
    u32 *w = note(l, L_DISCARD, 20 + rects * 16);
    if (w) {
        w[0] = idof(o), w[1] = r != NULL, w[2] = rects;
        if (r)
            w[3] = r->FirstSubresource, w[4] = r->NumSubresources;
        if (rects)
            memcpy(w + 5, r->pRects, rects * 16);
        DONE();
    }
    real_list.DiscardResource(l, o, r);
}

#define QUERY(name, method, op)                                                                                        \
    static void WINAPI name(List *l, ID3D12QueryHeap *h, D3D12_QUERY_TYPE t, UINT i) {                                 \
        u32 *w = note(l, op, 12);                                                                                      \
        if (w) {                                                                                                       \
            w[0] = idof(h), w[1] = t, w[2] = i;                                                                        \
            DONE();                                                                                                    \
        }                                                                                                              \
        real_list.method(l, h, t, i);                                                                                  \
    }
QUERY(list_begin_query, BeginQuery, L_BEGIN_QUERY)
QUERY(list_end_query, EndQuery, L_END_QUERY)

static void WINAPI list_resolve_query(List *l, ID3D12QueryHeap *h, D3D12_QUERY_TYPE t, UINT first, UINT n,
                                      ID3D12Resource *d, UINT64 at) {
    u32 *w = note(l, L_RESOLVE_QUERY, 32);
    if (w) {
        w[0] = idof(h), w[1] = t, w[2] = first, w[3] = n, w[4] = idof(d);
        *(u64 *)(w + 6) = at;
        DONE();
    }
    real_list.ResolveQueryData(l, h, t, first, n, d, at);
}

static void WINAPI list_predication(List *l, ID3D12Resource *b, UINT64 at, D3D12_PREDICATION_OP op) {
    u32 *w = note(l, L_PREDICATION, 16);
    if (w) {
        w[0] = idof(b), w[1] = op;
        *(u64 *)(w + 2) = at;
        DONE();
    }
    real_list.SetPredication(l, b, at, op);
}

static void WINAPI list_indirect(List *l, ID3D12CommandSignature *s, UINT n, ID3D12Resource *a, UINT64 at,
                                 ID3D12Resource *c, UINT64 count_at) {
    u32 *w = note(l, L_INDIRECT, 32);
    if (w) {
        w[0] = idof(s), w[1] = n, w[2] = idof(a), w[3] = idof(c);
        ((u64 *)w)[2] = at, ((u64 *)w)[3] = count_at;
        DONE();
    }
    real_list.ExecuteIndirect(l, s, n, a, at, c, count_at);
}

static void WINAPI list_resolve_region(List *l, ID3D12Resource *d, UINT ds, UINT x, UINT y, ID3D12Resource *s, UINT ss,
                                       D3D12_RECT *r, DXGI_FORMAT f, D3D12_RESOLVE_MODE m) {
    u32 *w = note(l, L_RESOLVE_REGION, 52);
    if (w) {
        w[0] = idof(d), w[1] = ds, w[2] = x, w[3] = y, w[4] = idof(s), w[5] = ss, w[6] = f, w[7] = m, w[8] = r != NULL;
        if (r)
            memcpy(w + 9, r, 16);
        DONE();
    }
    real_list.ResolveSubresourceRegion(l, d, ds, x, y, s, ss, r, f, m);
}

static void WINAPI list_immediate(List *l, UINT n, const D3D12_WRITEBUFFERIMMEDIATE_PARAMETER *p,
                                  const D3D12_WRITEBUFFERIMMEDIATE_MODE *m) {
    u32 *w = note(l, L_IMMEDIATE, 8 + n * 24);
    if (w) {
        w[0] = n;
        for (u32 i = 0; i < n; ++i) {
            u32 *e = w + 2 + i * 6;
            *(Address *)e = address_of(p[i].Dest);
            e[4] = p[i].Value, e[5] = m ? m[i] : 0;
        }
        DONE();
    }
    real_list.WriteBufferImmediate(l, n, p, m);
}

static void WINAPI list_begin_pass(List *l, UINT n, const D3D12_RENDER_PASS_RENDER_TARGET_DESC *t,
                                   const D3D12_RENDER_PASS_DEPTH_STENCIL_DESC *d, D3D12_RENDER_PASS_FLAGS f) {
    enum { T = sizeof(*t), D = sizeof(*d) };
    int resolves = d && (d->DepthEndingAccess.Type == 2 || d->StencilEndingAccess.Type == 2);
    for (u32 i = 0; i < n; ++i)
        resolves |= t[i].EndingAccess.Type == 2;
    if (resolves)
        refuse("BeginRenderPass with a resolve");
    u32 *w = note(l, L_BEGIN_PASS, 16 + n * T + D);
    if (w) {
        w[0] = n, w[1] = d != NULL, w[2] = f;
        D3D12_RENDER_PASS_RENDER_TARGET_DESC *q = (void *)(w + 4);
        for (u32 i = 0; i < n; ++i) {
            q[i] = t[i];
            *(Slot *)&q[i].cpuDescriptor = slot_of(t[i].cpuDescriptor.ptr, 0);
        }
        if (d) {
            D3D12_RENDER_PASS_DEPTH_STENCIL_DESC *e = (void *)(q + n);
            *e = *d;
            *(Slot *)&e->cpuDescriptor = slot_of(d->cpuDescriptor.ptr, 0);
        }
        DONE();
    }
    real_list.BeginRenderPass(l, n, t, d, f);
}

static void WINAPI list_end_pass(List *l) {
    if (note(l, L_END_PASS, 0))
        DONE();
    real_list.EndRenderPass(l);
}
