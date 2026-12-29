// All that a cell makes from its words: textures, views, tables and pipelines, and the way of a picture to the GPU and
// back. It belongs to the cell, and release() lets it go behind the fence. What fails is told by refuse().
//
//   make    image_of, view_of, table with srv and uav, rtv, dsv, results, compute, pipeline_of with graphics
//   record  fill, to, use_table, dispatch, open_pass, draw, clear_uav, bring; fill_buffer, bring_buffer
//   check   answer and texel_of, between open_check and close_check; advance goes from texel to texel

static inline void *keep(Cell *c, void *object) {
    if (c->keeps == KEPT)
        give_up("too many objects in", c->key, 0);
    return c->kept[c->keeps++] = object;
}

// ---- Resources

static inline UINT layers_of(UINT dim) {
    return dim == W_1DA || dim == W_2DA ? 3 : dim == W_CUBE ? 6 : dim == W_CUBEA ? 12 : 1;
}
static inline D3D12_RESOURCE_DESC shape_of(UINT form, UINT dim, UINT levels, UINT samples, UINT flags, UINT large) {
    const int line = dim == W_1D || dim == W_1DA, volume = dim == W_3D;
    return (D3D12_RESOURCE_DESC){
        .Dimension = line ? D3D12_RESOURCE_DIMENSION_TEXTURE1D : volume ? D3D12_RESOURCE_DIMENSION_TEXTURE3D :
                     D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        .Width = line ? 64 : large ? 260 : 16, .Height = line ? 1 : large ? 132 : 16,
        .DepthOrArraySize = (UINT16)(volume ? 8 : layers_of(dim)), .MipLevels = (UINT16)(samples > 1 ? 1 : levels),
        .Format = form, .SampleDesc = {samples, 0}, .Flags = flags};
}

// How many there are down to one texel.
static inline UINT levels_of(const D3D12_RESOURCE_DESC *d) {
    const UINT side = d->Width > d->Height ? (UINT)d->Width : d->Height;
    const UINT deep = d->Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D ? d->DepthOrArraySize : 1;
    UINT levels = 1;
    while ((side | deep) >> levels)
        ++levels;
    return levels;
}

static inline ID3D12Heap *make_heap(Cell *c, UINT64 bytes, UINT64 alignment, UINT flags) {
    const D3D12_HEAP_DESC desc = {bytes, {.Type = D3D12_HEAP_TYPE_DEFAULT}, alignment, flags};
    ID3D12Heap *heap = NULL;
    const HRESULT hr = ID3D12Device_CreateHeap(device, &desc, &IID_ID3D12Heap, (void **)&heap);
    return got(c, 0, hr, heap, "CreateHeap") ? heap : NULL;
}
// A resource in COMMON: at a place of a heap, or without one in memory of its own. `form` gives its pattern: the format of
// the view, when the resource has none of its own.
static inline int make_image(Cell *c, Image *m, UINT form, D3D12_RESOURCE_DESC desc, ID3D12Heap *heap, UINT64 at) {
    const D3D12_HEAP_PROPERTIES own = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    m->f = formats + form, m->state = D3D12_RESOURCE_STATE_COMMON;
    m->levels = desc.MipLevels ? desc.MipLevels : levels_of(&desc);
    m->layers = desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D ? 1 : desc.DepthOrArraySize;
    const HRESULT hr = heap ?
        ID3D12Device_CreatePlacedResource(device, heap, at, &desc, m->state, NULL, &IID_ID3D12Resource, (void **)&m->res) :
        ID3D12Device_CreateCommittedResource(device, &own, 0, &desc, m->state, NULL, &IID_ID3D12Resource, (void **)&m->res);
    m->desc = desc, m->desc.MipLevels = (UINT16)m->levels;
    return got(c, 0, hr, m->res, heap ? "CreatePlacedResource" : "CreateCommittedResource");
}
// The texture that the words of the cell describe. Games ask for all levels with a zero and with their number: here a
// texture with its own memory does the first, a placed one the second.
static inline Image *image_of(Cell *c) {
    const int depth = c->flags & D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL;
    Image *m = c->image;
    D3D12_RESOURCE_DESC desc = shape_of(c->res, c->dim, c->mips, c->count, c->flags, c->size);
    if (c->place) {
        if (!desc.MipLevels)
            desc.MipLevels = (UINT16)levels_of(&desc);
        const D3D12_RESOURCE_ALLOCATION_INFO room = ID3D12Device_GetResourceAllocationInfo(device, 0, 1, &desc);
        if (room.SizeInBytes == ~(UINT64)0 || !room.SizeInBytes)
            return refuse(c, 0, E_INVALIDARG, "GetResourceAllocationInfo"), NULL;
        if (!(m->heap = make_heap(c, room.SizeInBytes, room.Alignment, depth || c->flags & D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET ?
                                  D3D12_HEAP_FLAG_ALLOW_ONLY_RT_DS_TEXTURES : D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES)))
            return NULL;
    }
    // Whatever its format is called, a texture of depths gets depths.
    return make_image(c, m, depth && c->view == DXGI_FORMAT_R32_TYPELESS ? DXGI_FORMAT_D32_FLOAT : c->view, desc, m->heap, 0) ? m : NULL;
}
static inline int make_buffer(Cell *c, Image *m, UINT form, UINT64 bytes, UINT flags) {
    const D3D12_RESOURCE_DESC desc = {.Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = bytes, .Height = 1,
        .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR, .Flags = flags};
    return make_image(c, m, form, desc, NULL, 0);
}

// Texels of a level. The third is the depth or the layers.
static inline void size_of(const Image *m, UINT level, UINT size[3]) {
    const int volume = m->desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    const UINT wide = (UINT)m->desc.Width >> level, high = m->desc.Height >> level, deep = m->desc.DepthOrArraySize >> level;
    size[0] = wide ? wide : 1, size[1] = high ? high : 1, size[2] = volume ? deep ? deep : 1 : m->layers;
}
static inline UINT sub_of(const Image *m, UINT level, UINT layer, UINT plane) {
    return level + (layer + plane * m->layers) * m->levels;
}

// Goes over a texture, block by block and level by level: UINT at[5] = {0}; do ... while (advance(m, at));
static inline int advance(const Image *m, UINT at[5]) {
    UINT size[3];
    size_of(m, at[3], size);
    if ((at[0] += m->f->wide) < size[0])
        return 1;
    at[0] = 0;
    if ((at[1] += m->f->high) < size[1])
        return 1;
    at[1] = 0;
    if (++at[2] < size[2])
        return 1;
    at[2] = 0;
    return ++at[3] < m->levels;
}
static inline UINT blocks_in(const Image *m) {
    UINT at[5] = {0}, count = 0;
    do
        ++count;
    while (advance(m, at));
    return count;
}
// The bits that fill() gave this place.
static inline void pattern_of(const Image *m, const UINT at[5], UINT raw[4]) {
    pattern(m->f, at[0], at[1], at[2] + m->other, at[3], raw);
}

// ---- Lists

static inline void to(Cell *c, Image *m, UINT state) {
    if (m->state != state)
        barrier(c->list, m->res, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES, m->state, state);
    m->state = state;
}
static inline void settle(Cell *c, ID3D12Resource *r) {     // What programs wrote there is ready for the next ones.
    const D3D12_RESOURCE_BARRIER b = {.Type = D3D12_RESOURCE_BARRIER_TYPE_UAV, .UAV = {r}};
    ID3D12GraphicsCommandList_ResourceBarrier(c->list, 1, &b);
}

// ---- Texels in buffers

// Where the levels, layers and planes of a texture lie, from the first byte of its place on.
typedef struct {
    D3D12_RESOURCE_DESC desc;
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT foot[128];
    UINT rows[128], count;
    UINT64 bytes;                                   // Zero: Direct3D gave a layout that nobody can use.
} Layout;
static inline const Layout *layout_of(const Image *m) {
    static Layout known[4];
    static UINT turn;
    for (UINT i = 0; i < COUNT(known); ++i)
        if (known[i].count && !memcmp(&known[i].desc, &m->desc, sizeof(m->desc)))
            return known + i;
    Layout *l = known + turn++ % COUNT(known);
    l->desc = m->desc, l->bytes = 0, l->count = m->levels * m->layers * m->f->planes;
    if (l->count > COUNT(l->foot))
        give_up("too many levels and layers in", m->f->name, l->count);
    ID3D12Device_GetCopyableFootprints(device, &m->desc, 0, l->count, 0, l->foot, l->rows, NULL, &l->bytes);
    for (UINT i = 0; i < l->count; ++i) {
        const UINT64 rows = (UINT64)l->rows[i] * l->foot[i].Footprint.Depth;
        if (!rows || l->bytes > ROOM / 2 || l->foot[i].Offset + l->foot[i].Footprint.RowPitch * (rows - 1) >= l->bytes)
            l->bytes = 0;
    }
    return l;
}
static inline BYTE *texel_at(const Image *m, const Layout *l, BYTE *data, UINT x, UINT y, UINT z, UINT level, UINT plane) {
    const int volume = m->desc.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    const UINT sub = sub_of(m, level, volume ? 0 : z, plane), bytes = m->f->planes < 2 ? m->f->bytes : plane ? 1 : 4;
    const UINT row = y / m->f->high + (volume ? z * l->rows[sub] : 0);
    return data + l->foot[sub].Offset + (UINT64)row * l->foot[sub].Footprint.RowPitch + x / m->f->wide * bytes;
}
// The first bit of the stencil in the pattern of a format with two planes.
static inline UINT second_plane(const Format *f) { return f->bytes == 8 ? 32 : 24; }

static inline D3D12_TEXTURE_COPY_LOCATION in_image(const Image *m, UINT sub) {
    return (D3D12_TEXTURE_COPY_LOCATION){.pResource = m->res, .Type = D3D12_TEXTURE_COPY_TYPE_SUBRESOURCE_INDEX,
                                         .SubresourceIndex = sub};
}
static inline D3D12_TEXTURE_COPY_LOCATION in_buffer(ID3D12Resource *r, UINT64 at, const Image *m, UINT sub) {
    D3D12_TEXTURE_COPY_LOCATION l = {.pResource = r, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
                                     .PlacedFootprint = layout_of(m)->foot[sub]};
    l.PlacedFootprint.Offset += at;
    return l;
}

enum { ALL_PLANES = ~0 };
// Whether a subresource is of this plane.
static inline int in_plane(const Image *m, UINT sub, UINT plane) {
    return plane == (UINT)ALL_PLANES || sub / (m->levels * m->layers) == plane;
}
// Every texel gets its pattern. Leaves the texture in COPY_DEST.
static inline void fill_plane(Cell *c, Image *m, UINT plane) {
    const Layout *l = layout_of(m);
    if (!l->bytes) {
        refuse(c, 0, E_FAIL, "GetCopyableFootprints");
        return;
    }
    m->sent = take(&used.upload, l->bytes);
    for (UINT level = 0; level < m->levels; ++level) {
        UINT size[3], raw[4];
        size_of(m, level, size);
        for (UINT z = 0; z < size[2]; ++z)
            for (UINT y = 0; y < size[1]; y += m->f->high)
                for (UINT x = 0; x < size[0]; x += m->f->wide) {
                    pattern(m->f, x, y, z + m->other, level, raw);
                    if (m->f->planes > 1) {
                        *texel_at(m, l, up + m->sent, x, y, z, level, 1) = (BYTE)get(raw, second_plane(m->f), 8);
                        if (m->f->bytes == 4)       // Nothing may come from the byte beside 24 bits of depth.
                            raw[0] = (raw[0] & 0xffffff) | 0xcd000000;
                    }
                    memcpy(texel_at(m, l, up + m->sent, x, y, z, level, 0), raw, m->f->planes > 1 ? 4 : m->f->bytes);
                }
    }
    to(c, m, D3D12_RESOURCE_STATE_COPY_DEST);
    for (UINT sub = 0; sub < l->count; ++sub) {
        const D3D12_TEXTURE_COPY_LOCATION from = in_buffer(upload, m->sent, m, sub), at = in_image(m, sub);
        if (in_plane(m, sub, plane))
            ID3D12GraphicsCommandList_CopyTextureRegion(c->list, &at, 0, 0, 0, &from, NULL);
    }
}
static inline void fill(Cell *c, Image *m) { fill_plane(c, m, ALL_PLANES); }
// All of the texture comes back, for texel_of(). Leaves it in COPY_SOURCE.
static inline void bring_plane(Cell *c, Image *m, UINT plane) {
    const Layout *l = layout_of(m);
    if (!l->bytes) {
        refuse(c, 0, E_FAIL, "GetCopyableFootprints");
        return;
    }
    m->shown = take(&used.picture, l->bytes);
    memset(shown + m->shown, 0xcd, l->bytes);
    to(c, m, D3D12_RESOURCE_STATE_COPY_SOURCE);
    for (UINT sub = 0; sub < l->count; ++sub) {
        const D3D12_TEXTURE_COPY_LOCATION from = in_image(m, sub), at = in_buffer(picture, m->shown, m, sub);
        if (in_plane(m, sub, plane))
            ID3D12GraphicsCommandList_CopyTextureRegion(c->list, &at, 0, 0, 0, &from, NULL);
    }
}
static inline void bring(Cell *c, Image *m) { bring_plane(c, m, ALL_PLANES); }
// The same for a buffer, whose elements have the pattern of one row.
static inline UINT elements_in(const Image *m) { return (UINT)m->desc.Width / m->f->bytes; }
static inline BYTE *pour(Cell *c, Image *m) {       // Records the copy. The caller writes the bytes.
    m->sent = take(&used.upload, m->desc.Width);
    to(c, m, D3D12_RESOURCE_STATE_COPY_DEST);
    ID3D12GraphicsCommandList_CopyBufferRegion(c->list, m->res, 0, upload, m->sent, m->desc.Width);
    return up + m->sent;
}
static inline void element(const Image *m, UINT i, UINT raw[4]) { pattern_of(m, (UINT[5]){i}, raw); }
static inline void fill_buffer(Cell *c, Image *m) {
    BYTE *data = pour(c, m);
    for (UINT i = 0; i < elements_in(m); ++i) {
        UINT raw[4];
        element(m, i, raw);
        memcpy(data + i * m->f->bytes, raw, m->f->bytes);
    }
}
static inline void bring_buffer(Cell *c, Image *m) {
    m->shown = take(&used.picture, m->desc.Width);
    memset(shown + m->shown, 0xcd, m->desc.Width);
    to(c, m, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyBufferRegion(c->list, picture, m->shown, m->res, 0, m->desc.Width);
}
static inline void element_of(const Image *m, UINT i, UINT raw[4]) {
    raw[0] = raw[1] = raw[2] = raw[3] = 0;
    memcpy(raw, shown + m->shown + i * m->f->bytes, m->f->bytes);
}
// The bits of a texel or block that came back, as pattern() has them, and which of them count.
static inline void texel_of(const Image *m, UINT x, UINT y, UINT z, UINT level, UINT raw[4]) {
    const Layout *l = layout_of(m);
    raw[0] = raw[1] = raw[2] = raw[3] = 0;
    if (!l->bytes)
        return;
    memcpy(raw, texel_at(m, l, shown + m->shown, x, y, z, level, 0), m->f->planes > 1 ? 4 : m->f->bytes);
    if (m->f->planes > 1)
        put(raw, second_plane(m->f), 8, *texel_at(m, l, shown + m->shown, x, y, z, level, 1));
}
static inline void mask_of_image(const Image *m, UINT mask[4]) {
    mask_of(m->f, mask);
    if (m->f->planes > 1)
        mask[0] = ~0u, mask[1] = m->f->bytes == 8 ? 255 : 0;
}

// ---- What programs read and write beside their views

// Bytes for the root SRV `wanted`, which begins with the first byte of `upload`. Returns the place, for Now.at.
static inline UINT give(const void *data, UINT bytes) {
    const UINT at = (UINT)take(&used.upload, bytes);
    memcpy(up + at, data, bytes);
    return at;
}
// Room in the root UAV `result`, for Now.to. It holds 0xcd before the list runs. Only while the cell is made.
static inline UINT results(Cell *c, UINT bytes) {
    const UINT at = (UINT)take(&used.work, bytes);
    if (!c->results_end)
        c->results = at;
    c->results_end = at + bytes;
    return at;
}
static inline const UINT *answer(UINT at) { return (const UINT *)(down + at); }

// ---- Views

enum { VIEWS = 256, SAMPLERS = 16, TARGETS = 32 };  // of each cell, in heaps for a whole batch
enum { FAR_AWAY = 39 };                             // Where a table without an end has the view of its cell.
typedef struct { ID3D12DescriptorHeap *heap; SIZE_T cpu; UINT64 gpu; UINT step, each; } Heap;
static Heap views, samplers, targets, depths, asides;   // `asides` is only for the processor.

static inline D3D12_CPU_DESCRIPTOR_HANDLE cpu(const Heap *h, UINT slot) {
    return (D3D12_CPU_DESCRIPTOR_HANDLE){h->cpu + (SIZE_T)slot * h->step};
}
static inline D3D12_GPU_DESCRIPTOR_HANDLE gpu(const Heap *h, UINT slot) {
    return (D3D12_GPU_DESCRIPTOR_HANDLE){h->gpu + (UINT64)slot * h->step};
}
static inline UINT next(const Heap *h, const Cell *c, UINT *count, UINT more) {
    if (*count + more > h->each)
        give_up("too many descriptors in", c->key, 0);
    *count += more;
    return c->seat * h->each + *count - more;
}
static inline UINT slots(Cell *c, UINT count) { return next(&views, c, &c->slots, count); }

// As the words of a cell name it: 0 mips or 0 slices are all from the first one on. `slice` is also a face or a W slice.
typedef struct { UINT form, dim, mip, mips, slice, count, map; float clamp; } View;
static inline View view_of(const Cell *c) {
    return (View){c->view, c->vdim, c->vmip, c->vmips, c->vslice, c->vcount, c->map, (Value){.u = {c->clamp}}.f[0]};
}
static inline UINT layers_in(const Image *m, const View *v) {
    UINT size[3];
    size_of(m, v->mip, size);
    return v->count ? v->count : size[2] - v->slice;
}
static inline UINT plane_of(UINT form) { return form == 22 || form == 47; }

static inline D3D12_SHADER_RESOURCE_VIEW_DESC srv_desc(const Image *m, const View *v) {
    const UINT mips = v->mips ? v->mips : ~0u, count = layers_in(m, v), plane = plane_of(v->form);
    D3D12_SHADER_RESOURCE_VIEW_DESC d = {.Format = v->form, .Shader4ComponentMapping = v->map};
    if (m->desc.SampleDesc.Count > 1) {
        d.ViewDimension = v->dim == W_2DA ? D3D12_SRV_DIMENSION_TEXTURE2DMSARRAY : D3D12_SRV_DIMENSION_TEXTURE2DMS;
        if (v->dim == W_2DA)
            d.Texture2DMSArray = (D3D12_TEX2DMS_ARRAY_SRV){v->slice, count};
        return d;
    }
    switch (v->dim) {
    case W_1D:
        d.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE1D;
        d.Texture1D = (D3D12_TEX1D_SRV){v->mip, mips, v->clamp};
        break;
    case W_1DA:
        d.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE1DARRAY;
        d.Texture1DArray = (D3D12_TEX1D_ARRAY_SRV){v->mip, mips, v->slice, count, v->clamp};
        break;
    case W_2D:
        d.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
        d.Texture2D = (D3D12_TEX2D_SRV){v->mip, mips, plane, v->clamp};
        break;
    case W_2DA:
        d.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2DARRAY;
        d.Texture2DArray = (D3D12_TEX2D_ARRAY_SRV){v->mip, mips, v->slice, count, plane, v->clamp};
        break;
    case W_CUBE:
        d.ViewDimension = D3D12_SRV_DIMENSION_TEXTURECUBE;
        d.TextureCube = (D3D12_TEXCUBE_SRV){v->mip, mips, v->clamp};
        break;
    case W_CUBEA:                                   // `count` is of cubes.
        d.ViewDimension = D3D12_SRV_DIMENSION_TEXTURECUBEARRAY;
        d.TextureCubeArray = (D3D12_TEXCUBE_ARRAY_SRV){v->mip, mips, v->slice, v->count ? v->count : count / 6, v->clamp};
        break;
    case W_3D:
        d.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE3D;
        d.Texture3D = (D3D12_TEX3D_SRV){v->mip, mips, v->clamp};
        break;
    }
    return d;
}
static inline D3D12_UNORDERED_ACCESS_VIEW_DESC uav_desc(const Image *m, const View *v) {
    const UINT count = layers_in(m, v);
    D3D12_UNORDERED_ACCESS_VIEW_DESC d = {.Format = v->form};
    switch (v->dim) {
    case W_1D:
        d.ViewDimension = D3D12_UAV_DIMENSION_TEXTURE1D;
        d.Texture1D.MipSlice = v->mip;
        break;
    case W_1DA:
        d.ViewDimension = D3D12_UAV_DIMENSION_TEXTURE1DARRAY;
        d.Texture1DArray = (D3D12_TEX1D_ARRAY_UAV){v->mip, v->slice, count};
        break;
    case W_2D:
        d.ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2D;
        d.Texture2D.MipSlice = v->mip;
        break;
    case W_3D:
        d.ViewDimension = D3D12_UAV_DIMENSION_TEXTURE3D;
        d.Texture3D = (D3D12_TEX3D_UAV){v->mip, v->slice, count};
        break;
    default:                                        // A cube is written as its faces.
        d.ViewDimension = D3D12_UAV_DIMENSION_TEXTURE2DARRAY;
        d.Texture2DArray = (D3D12_TEX2D_ARRAY_UAV){v->mip, v->slice, count, 0};
    }
    return d;
}
// With a format it is typed, with a stride structured, with neither raw. `first` and `count` are elements: texels,
// structures or words.
static inline D3D12_SHADER_RESOURCE_VIEW_DESC buffer_srv_desc(UINT form, UINT stride, UINT first, UINT count) {
    return (D3D12_SHADER_RESOURCE_VIEW_DESC){
        .Format = form ? form : stride ? DXGI_FORMAT_UNKNOWN : DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D12_SRV_DIMENSION_BUFFER, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING,
        .Buffer = {first, count, form ? 0 : stride, form || stride ? 0 : D3D12_BUFFER_SRV_FLAG_RAW}};
}
static inline D3D12_UNORDERED_ACCESS_VIEW_DESC buffer_uav_desc(UINT form, UINT stride, UINT first, UINT count) {
    return (D3D12_UNORDERED_ACCESS_VIEW_DESC){
        .Format = form ? form : stride ? DXGI_FORMAT_UNKNOWN : DXGI_FORMAT_R32_TYPELESS,
        .ViewDimension = D3D12_UAV_DIMENSION_BUFFER,
        .Buffer = {first, count, form ? 0 : stride, 0, form || stride ? 0 : D3D12_BUFFER_UAV_FLAG_RAW}};
}
static inline void srv(UINT slot, const Image *m, const View *v) {
    const D3D12_SHADER_RESOURCE_VIEW_DESC d = srv_desc(m, v);
    ID3D12Device_CreateShaderResourceView(device, m->res, &d, cpu(&views, slot));
}
static inline void uav(UINT slot, const Image *m, const View *v) {
    const D3D12_UNORDERED_ACCESS_VIEW_DESC d = uav_desc(m, v);
    ID3D12Device_CreateUnorderedAccessView(device, m->res, NULL, &d, cpu(&views, slot));
}
static inline D3D12_CPU_DESCRIPTOR_HANDLE rtv(Cell *c, const Image *m, const View *v) {
    const D3D12_CPU_DESCRIPTOR_HANDLE at = cpu(&targets, next(&targets, c, &c->targets, 1));
    const UINT count = layers_in(m, v), samples = m->desc.SampleDesc.Count;
    D3D12_RENDER_TARGET_VIEW_DESC d = {.Format = v->form};
    switch (v->dim) {
    case W_1D:
        d.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE1D;
        d.Texture1D.MipSlice = v->mip;
        break;
    case W_1DA:
        d.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE1DARRAY;
        d.Texture1DArray = (D3D12_TEX1D_ARRAY_RTV){v->mip, v->slice, count};
        break;
    case W_2D:
        d.ViewDimension = samples > 1 ? D3D12_RTV_DIMENSION_TEXTURE2DMS : D3D12_RTV_DIMENSION_TEXTURE2D;
        if (samples == 1)
            d.Texture2D.MipSlice = v->mip;
        break;
    case W_3D:
        d.ViewDimension = D3D12_RTV_DIMENSION_TEXTURE3D;
        d.Texture3D = (D3D12_TEX3D_RTV){v->mip, v->slice, count};
        break;
    default:
        d.ViewDimension = samples > 1 ? D3D12_RTV_DIMENSION_TEXTURE2DMSARRAY : D3D12_RTV_DIMENSION_TEXTURE2DARRAY;
        if (samples > 1)
            d.Texture2DMSArray = (D3D12_TEX2DMS_ARRAY_RTV){v->slice, count};
        else
            d.Texture2DArray = (D3D12_TEX2D_ARRAY_RTV){v->mip, v->slice, count, 0};
    }
    ID3D12Device_CreateRenderTargetView(device, m->res, &d, at);
    return at;
}
static inline D3D12_CPU_DESCRIPTOR_HANDLE dsv(Cell *c, const Image *m, const View *v, UINT flags) {
    const D3D12_CPU_DESCRIPTOR_HANDLE at = cpu(&depths, next(&depths, c, &c->depths, 1));
    const UINT count = layers_in(m, v), samples = m->desc.SampleDesc.Count;
    D3D12_DEPTH_STENCIL_VIEW_DESC d = {.Format = v->form, .Flags = flags};
    switch (v->dim) {
    case W_1D:
        d.ViewDimension = D3D12_DSV_DIMENSION_TEXTURE1D;
        d.Texture1D.MipSlice = v->mip;
        break;
    case W_1DA:
        d.ViewDimension = D3D12_DSV_DIMENSION_TEXTURE1DARRAY;
        d.Texture1DArray = (D3D12_TEX1D_ARRAY_DSV){v->mip, v->slice, count};
        break;
    case W_2D:
        d.ViewDimension = samples > 1 ? D3D12_DSV_DIMENSION_TEXTURE2DMS : D3D12_DSV_DIMENSION_TEXTURE2D;
        if (samples == 1)
            d.Texture2D.MipSlice = v->mip;
        break;
    default:
        d.ViewDimension = samples > 1 ? D3D12_DSV_DIMENSION_TEXTURE2DMSARRAY : D3D12_DSV_DIMENSION_TEXTURE2DARRAY;
        if (samples > 1)
            d.Texture2DMSArray = (D3D12_TEX2DMS_ARRAY_DSV){v->slice, count};
        else
            d.Texture2DArray = (D3D12_TEX2D_ARRAY_DSV){v->mip, v->slice, count};
    }
    ID3D12Device_CreateDepthStencilView(device, m->res, &d, at);
    return at;
}
// Direct3D wants the view twice for a clear: in the heap that the list has, and in one that only the processor sees.
static inline void clear_uav(Cell *c, ID3D12Resource *r, const D3D12_UNORDERED_ACCESS_VIEW_DESC *d, const Value *v, int floats,
                             UINT count, const D3D12_RECT *rects) {
    const UINT slot = slots(c, 1), aside = next(&asides, c, &c->asides, 1);
    ID3D12Device_CreateUnorderedAccessView(device, r, NULL, d, cpu(&views, slot));
    ID3D12Device_CreateUnorderedAccessView(device, r, NULL, d, cpu(&asides, aside));
    if (floats)
        ID3D12GraphicsCommandList_ClearUnorderedAccessViewFloat(c->list, gpu(&views, slot), cpu(&asides, aside), r, v->f, count, rects);
    else
        ID3D12GraphicsCommandList_ClearUnorderedAccessViewUint(c->list, gpu(&views, slot), cpu(&asides, aside), r, v->u, count, rects);
}

// ---- Tables

// Registers t of a view, and from ON_WRITE on registers u, by its shape. The programs have the same numbers in Now.dim.
enum { ON_BUFFER, ON_1D, ON_1DA, ON_2D, ON_2DA, ON_3D, ON_CUBE, ON_CUBEA, ON_MS, ON_MSA, ON_WRITE, IN_TABLE = 16 };
static const UINT shapes[10] = {W_BUFFER, W_1D, W_1DA, W_2D, W_2DA, W_3D, W_CUBE, W_CUBEA, W_2D, W_2DA};
static inline UINT register_of(UINT dim) {
    UINT i = 0;
    while (i < ON_CUBEA && shapes[i] != dim)
        ++i;
    return i;
}
enum { AS_FLOAT, AS_UINT, AS_INT };                 // What a program gets from a view.
static inline UINT as_of(UINT form) {
    const UINT kind = kind_of(formats + form);
    return kind == UINTS ? AS_UINT : kind == SINTS ? AS_INT : AS_FLOAT;
}

// Metal has no empty views, so each register begins with a small texture that holds 77 everywhere: no check expects it.
static Image fillers[IN_TABLE];
static ID3D12RootSignature *roots;                  // The one that all programs of matrix.hlsl bring.

// Sixteen views for programs that get `as`, all of them with something. The cell puts its own on top.
static inline void table_from(UINT first, UINT as) {
    const UINT form = DXGI_FORMAT_R32_FLOAT + as;
    for (UINT i = 0; i < IN_TABLE; ++i) {
        const View v = {.form = form, .dim = shapes[i % ON_WRITE], .map = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
        if (i % ON_WRITE == ON_BUFFER) {
            const D3D12_SHADER_RESOURCE_VIEW_DESC s = buffer_srv_desc(form, 0, 0, 16);
            const D3D12_UNORDERED_ACCESS_VIEW_DESC u = buffer_uav_desc(form, 0, 0, 16);
            if (i)
                ID3D12Device_CreateUnorderedAccessView(device, fillers[i].res, NULL, &u, cpu(&views, first + i));
            else
                ID3D12Device_CreateShaderResourceView(device, fillers[i].res, &s, cpu(&views, first + i));
        } else if (i < ON_WRITE)
            srv(first + i, fillers + i, &v);
        else
            uav(first + i, fillers + i, &v);
    }
}
static inline UINT table(Cell *c, UINT as) {        // Returns the first slot.
    const UINT first = slots(c, IN_TABLE);
    table_from(first, as);
    return first;
}
static inline void use_table(Cell *c, UINT first) {
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(c->list, 3, gpu(&views, first));
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(c->list, 3, gpu(&views, first));
}
// A table without an end, at the end of the heap: it has all that lies behind it. Metal has no empty views, and Black refuses
// a stale one there even if no program looks at it, so all of them hold something. The slot of the cell is FAR_AWAY further.
static inline UINT open_table(Cell *c, UINT as) {
    const UINT first = CELLS * VIEWS + c->seat * (FAR_AWAY + 1);
    const View v = {.form = DXGI_FORMAT_R32_FLOAT + as, .dim = W_2D, .map = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
    for (UINT i = first; i < CELLS * (VIEWS + FAR_AWAY + 1); ++i)
        srv(i, fillers + ON_2D, &v);
    return first;
}
static inline void use_open_table(Cell *c, UINT first) {    // The one without an end.
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(c->list, 5, gpu(&views, first));
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(c->list, 5, gpu(&views, first));
}
static inline UINT sampler(Cell *c, const D3D12_SAMPLER_DESC *d) {
    const UINT slot = next(&samplers, c, &c->sampler_slots, 1);
    ID3D12Device_CreateSampler(device, d, cpu(&samplers, slot));
    return slot;
}
static inline void use_sampler(Cell *c, UINT slot) {
    ID3D12GraphicsCommandList_SetComputeRootDescriptorTable(c->list, 4, gpu(&samplers, slot));
    ID3D12GraphicsCommandList_SetGraphicsRootDescriptorTable(c->list, 4, gpu(&samplers, slot));
}

// ---- Pipelines

typedef struct { const BYTE *bytes; UINT size; } Code;
#define CODE(name) ((Code){name, sizeof(name)})
// The variant of a program for what its view gives: load_f_cs, load_u_cs or load_i_cs.
#define PICK(name, stage, as) (((const Code[]){CODE(name##_f_##stage), CODE(name##_u_##stage), CODE(name##_i_##stage)})[as])

// They are made at their first use and kept, a refused one too. A cell that runs alone makes its own, so that Black says
// once more what is wrong. The whole description is compared, as bytes: clear it before it is filled in.
static inline ID3D12PipelineState *pipeline(Cell *c, UINT word, const D3D12_GRAPHICS_PIPELINE_STATE_DESC *graphics, Code compute) {
    static struct { D3D12_GRAPHICS_PIPELINE_STATE_DESC graphics; const BYTE *compute; ID3D12PipelineState *pso; HRESULT hr; } known[512];
    static UINT count;
    UINT i = alone ? count : 0;
    while (i < count && (known[i].compute != compute.bytes || (graphics && memcmp(&known[i].graphics, graphics, sizeof(*graphics)))))
        ++i;
    ID3D12PipelineState *pso = i < count ? known[i].pso : NULL;
    HRESULT hr = i < count ? known[i].hr : S_OK;
    if (i == count) {
        const D3D12_COMPUTE_PIPELINE_STATE_DESC d = {.pRootSignature = roots, .CS = {compute.bytes, compute.size}};
        const UINT64 start = clock_us();
        hr = graphics ? ID3D12Device_CreateGraphicsPipelineState(device, graphics, &IID_ID3D12PipelineState, (void **)&pso) :
                        ID3D12Device_CreateComputePipelineState(device, &d, &IID_ID3D12PipelineState, (void **)&pso);
        spent.us += clock_us() - start, ++spent.pipelines;
        if (!alone && count < COUNT(known)) {
            if (graphics)
                known[i].graphics = *graphics;
            known[i].compute = compute.bytes, known[i].pso = pso, known[i].hr = hr, ++count;
        } else if (pso)
            keep(c, pso);
    }
    return got(c, word, hr, pso, graphics ? "CreateGraphicsPipelineState" : "CreateComputePipelineState") ? pso : NULL;
}
static inline ID3D12PipelineState *compute(Cell *c, UINT word, Code code) { return pipeline(c, word, NULL, code); }
static inline ID3D12PipelineState *graphics(Cell *c, UINT word, const D3D12_GRAPHICS_PIPELINE_STATE_DESC *d) {
    return pipeline(c, word, d, (Code){0});
}
static inline D3D12_SHADER_BYTECODE program(Code code) { return (D3D12_SHADER_BYTECODE){code.bytes, code.size}; }

// For a cell with a root signature of its own. These stand first in what it keeps.
static inline ID3D12RootSignature *own_roots(Cell *c, const D3D12_ROOT_SIGNATURE_DESC *d) {
    ID3D12RootSignature *own = NULL;
    ID3DBlob *blob = NULL, *why = NULL;
    HRESULT hr = D3D12SerializeRootSignature(d, D3D_ROOT_SIGNATURE_VERSION_1, &blob, &why);
    if (SUCCEEDED(hr) && blob)
        hr = ID3D12Device_CreateRootSignature(device, 0, ID3D10Blob_GetBufferPointer(blob), ID3D10Blob_GetBufferSize(blob),
                                              &IID_ID3D12RootSignature, (void **)&own);
    if (blob)
        ID3D10Blob_Release(blob);
    if (why)
        ID3D10Blob_Release(why);
    return got(c, 0, hr, own, "CreateRootSignature") ? keep(c, own) : NULL;
}
static inline ID3D12PipelineState *compute_with(Cell *c, ID3D12RootSignature *own, Code code) {
    const D3D12_COMPUTE_PIPELINE_STATE_DESC d = {.pRootSignature = own, .CS = program(code)};
    ID3D12PipelineState *pso = NULL;
    const HRESULT hr = ID3D12Device_CreateComputePipelineState(device, &d, &IID_ID3D12PipelineState, (void **)&pso);
    return got(c, 0, hr, pso, "CreateComputePipelineState") ? keep(c, pso) : NULL;
}

// The pipeline that the words of the cell describe.
static inline void pipeline_of(const Cell *c, D3D12_GRAPHICS_PIPELINE_STATE_DESC *d) {
    memset(d, 0, sizeof(*d));
    d->pRootSignature = roots;
    d->VS = program(c->shape == W_clipped ? CODE(clipped_vs) : CODE(corner_vs));
    switch (c->ps) {
    case W_plain: d->PS = program(PICK(plain, ps, as_of(c->rt[0]))); break;
    case W_plain_u: d->PS = program(CODE(plain_u_ps)); break;
    case W_eight: d->PS = program(CODE(eight_ps)); break;
    case W_dual: d->PS = program(CODE(dual_ps)); break;
    case W_faded: d->PS = program(CODE(faded_ps)); break;
    case W_gbuffer: d->PS = program(CODE(gbuffer_ps)); break;
    case W_hole: d->PS = program(CODE(hole_ps)); break;
    case W_paint: d->PS = program(CODE(paint_ps)); break;
    }
    d->BlendState.AlphaToCoverageEnable = c->a2c;
    d->BlendState.IndependentBlendEnable = c->ind;
    for (UINT i = 0; i < 8; ++i) {
        D3D12_RENDER_TARGET_BLEND_DESC *b = d->BlendState.RenderTarget + i;
        b->BlendEnable = c->blend[i], b->LogicOpEnable = c->logic, b->LogicOp = c->logicop;
        b->SrcBlend = c->src[i], b->DestBlend = c->dst[i], b->BlendOp = c->op[i];
        b->SrcBlendAlpha = c->srca[i], b->DestBlendAlpha = c->dsta[i], b->BlendOpAlpha = c->opa[i];
        b->RenderTargetWriteMask = (UINT8)c->mask[i];
    }
    d->SampleMask = c->smask;
    d->RasterizerState.FillMode = c->fill, d->RasterizerState.CullMode = c->cull;
    d->RasterizerState.FrontCounterClockwise = c->ccw;
    d->RasterizerState.DepthBias = (INT)c->bias;
    d->RasterizerState.DepthBiasClamp = (Value){.u = {c->clamp}}.f[0];
    d->RasterizerState.SlopeScaledDepthBias = (Value){.u = {c->slope}}.f[0];
    d->RasterizerState.DepthClipEnable = c->clip, d->RasterizerState.MultisampleEnable = c->ms;
    d->RasterizerState.AntialiasedLineEnable = c->aa, d->RasterizerState.ForcedSampleCount = c->forced;
    d->RasterizerState.ConservativeRaster = c->conservative;
    d->DepthStencilState.DepthEnable = c->depth, d->DepthStencilState.DepthWriteMask = c->zwrite;
    d->DepthStencilState.DepthFunc = c->zfunc, d->DepthStencilState.StencilEnable = c->stencil;
    d->DepthStencilState.StencilReadMask = (UINT8)c->sread, d->DepthStencilState.StencilWriteMask = (UINT8)c->swrite;
    D3D12_DEPTH_STENCILOP_DESC *front = &d->DepthStencilState.FrontFace, *behind = &d->DepthStencilState.BackFace;
    front->StencilFailOp = c->sfail, front->StencilDepthFailOp = c->szfail;
    front->StencilPassOp = c->spass, front->StencilFunc = c->sfunc;
    *behind = *front;
    behind->StencilPassOp = c->bpass ? c->bpass : c->spass, behind->StencilFunc = c->bfunc ? c->bfunc : c->sfunc;
    d->IBStripCutValue = c->strip, d->PrimitiveTopologyType = c->topo;
    d->NumRenderTargets = c->n;
    for (UINT i = 0; i < c->n && i < 8; ++i)
        d->RTVFormats[i] = c->rt[i];
    d->DSVFormat = c->ds, d->SampleDesc.Count = c->count;
}

// ---- Work

// The constants of all programs, `Now` in matrix.hlsl.
typedef struct { UINT size[3], op, dim, mip, at, to; float value[4], more[4]; } Now;

static inline void dispatch(Cell *c, ID3D12PipelineState *pso, const Now *now, UINT x, UINT y, UINT z) {
    ID3D12GraphicsCommandList_SetPipelineState(c->list, pso);
    ID3D12GraphicsCommandList_SetComputeRoot32BitConstants(c->list, 0, sizeof(*now) / 4, now, 0);
    ID3D12GraphicsCommandList_Dispatch(c->list, x, y, z);
}
// For the programs with 64 threads, one for each texel.
static inline void dispatch_texels(Cell *c, ID3D12PipelineState *pso, const Now *now) {
    dispatch(c, pso, now, (now->size[0] * now->size[1] * now->size[2] + 63) / 64, 1, 1);
}

// Two triangles over the pixels from x0 to x1 and from y0 to y1, clockwise, as six places in clip space. The depth goes in
// a line from za at the left edge to zb at the right one.
static inline void square(float (*p)[4], float x0, float y0, float x1, float y1, float za, float zb, UINT wide, UINT high) {
    static const UINT corners[6] = {0, 1, 2, 2, 1, 3};
    for (UINT i = 0; i < 6; ++i) {
        const UINT right = corners[i] & 1, low = corners[i] >> 1;
        p[i][0] = 2 * (right ? x1 : x0) / (float)wide - 1, p[i][1] = 1 - 2 * (low ? y1 : y0) / (float)high;
        p[i][2] = right ? zb : za, p[i][3] = 1;
    }
}
// Draws to the whole of these targets from here on.
static inline void open_pass(Cell *c, UINT count, const D3D12_CPU_DESCRIPTOR_HANDLE *colors, const D3D12_CPU_DESCRIPTOR_HANDLE *depth,
                             UINT wide, UINT high) {
    const D3D12_VIEWPORT port = {0, 0, (float)wide, (float)high, 0, 1};
    const D3D12_RECT all = {0, 0, (LONG)wide, (LONG)high};
    ID3D12GraphicsCommandList_OMSetRenderTargets(c->list, count, colors, FALSE, depth);
    ID3D12GraphicsCommandList_RSSetViewports(c->list, 1, &port);
    ID3D12GraphicsCommandList_RSSetScissorRects(c->list, 1, &all);
}
static inline void draw(Cell *c, ID3D12PipelineState *pso, const Now *now, UINT topology, UINT count) {
    ID3D12GraphicsCommandList_SetPipelineState(c->list, pso);
    ID3D12GraphicsCommandList_SetGraphicsRoot32BitConstants(c->list, 0, sizeof(*now) / 4, now, 0);
    ID3D12GraphicsCommandList_IASetPrimitiveTopology(c->list, topology);
    ID3D12GraphicsCommandList_DrawInstanced(c->list, count, 1, 0, 0);
}

// ---- The list of a cell

static int begin(Cell *c) {
    const HRESULT hr = ID3D12Device_CreateCommandList(device, 0, D3D12_COMMAND_LIST_TYPE_DIRECT, pool, NULL,
                                                      &IID_ID3D12GraphicsCommandList, (void **)&c->list);
    if (!got(c, 0, hr, c->list, "CreateCommandList"))
        return 0;
    ID3D12DescriptorHeap *const heaps[2] = {views.heap, samplers.heap};
    const UINT64 wanted = ID3D12Resource_GetGPUVirtualAddress(upload), result = ID3D12Resource_GetGPUVirtualAddress(work);
    ID3D12GraphicsCommandList_SetDescriptorHeaps(c->list, 2, heaps);
    ID3D12GraphicsCommandList_SetComputeRootSignature(c->list, roots);
    ID3D12GraphicsCommandList_SetGraphicsRootSignature(c->list, roots);
    ID3D12GraphicsCommandList_SetComputeRootShaderResourceView(c->list, 1, wanted);
    ID3D12GraphicsCommandList_SetGraphicsRootShaderResourceView(c->list, 1, wanted);
    ID3D12GraphicsCommandList_SetComputeRootUnorderedAccessView(c->list, 2, result);
    ID3D12GraphicsCommandList_SetGraphicsRootUnorderedAccessView(c->list, 2, result);
    if (c->results_end) {
        memset(down + c->results, 0xcd, c->results_end - c->results);
        barrier(c->list, work, 0, D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST);
        for (UINT at = c->results; at < c->results_end; at += FILL)
            ID3D12GraphicsCommandList_CopyBufferRegion(c->list, work, at, upload, 0, c->results_end - at < FILL ? c->results_end - at : FILL);
        barrier(c->list, work, 0, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
    }
    return 1;
}
static int end(Cell *c) {
    if (c->results_end) {
        barrier(c->list, work, 0, D3D12_RESOURCE_STATE_UNORDERED_ACCESS, D3D12_RESOURCE_STATE_COPY_SOURCE);
        ID3D12GraphicsCommandList_CopyBufferRegion(c->list, back, c->results, work, c->results, c->results_end - c->results);
        barrier(c->list, work, 0, D3D12_RESOURCE_STATE_COPY_SOURCE, D3D12_RESOURCE_STATE_COMMON);
    }
    const HRESULT hr = ID3D12GraphicsCommandList_Close(c->list);
    if (FAILED(hr))
        refuse(c, 0, hr, "Close");
    return SUCCEEDED(hr);
}

// For a cell that sends its lists by itself while it is made, one or several at once: begin(c), record, finished(c), and then
// sent(c, count, lists). The list is NULL when it does not close.
static inline ID3D12CommandList *finished(Cell *c) {
    ID3D12GraphicsCommandList *list = c->list;
    const int good = end(c);
    keep(c, list);
    c->list = NULL;
    return good ? (ID3D12CommandList *)list : NULL;
}
static inline int sent(Cell *c, UINT count, ID3D12CommandList *const *lists) {
    for (UINT i = 0; i < count; ++i)
        if (!lists[i])
            return 0;
    ID3D12CommandQueue_ExecuteCommandLists(queue, count, lists);
    if (wait_gpu())
        return 1;
    refuse(c, 0, E_FAIL, "GetCompletedValue");
    return 0;
}

static inline Heap open_heap(UINT kind, UINT flags, UINT each, UINT more) {
    const D3D12_DESCRIPTOR_HEAP_DESC d = {.Type = kind, .NumDescriptors = (each + more) * CELLS, .Flags = flags};
    Heap h = {.step = ID3D12Device_GetDescriptorHandleIncrementSize(device, kind), .each = each};
    const HRESULT hr = ID3D12Device_CreateDescriptorHeap(device, &d, &IID_ID3D12DescriptorHeap, (void **)&h.heap);
    if (FAILED(hr) || !h.heap)
        give_up("no", "descriptor heap", (UINT)hr);
    h.cpu = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(h.heap).ptr;
    if (flags)
        h.gpu = ID3D12DescriptorHeap_GetGPUDescriptorHandleForHeapStart(h.heap).ptr;
    return h;
}
// What all cells share. Without a filler the others still run, and the journal says which one is missing.
static void prepare(void) {
    static const float seventy_seven[4] = {77, 77, 77, 77};
    static Cell c;                                  // Nobody's cell, for the helpers.
    views = open_heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, VIEWS, FAR_AWAY + 1);
    samplers = open_heap(D3D12_DESCRIPTOR_HEAP_TYPE_SAMPLER, D3D12_DESCRIPTOR_HEAP_FLAG_SHADER_VISIBLE, SAMPLERS, 0);
    targets = open_heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, 0, TARGETS, 1);    // Nobody writes the last ones.
    depths = open_heap(D3D12_DESCRIPTOR_HEAP_TYPE_DSV, 0, TARGETS, 0);
    asides = open_heap(D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, 0, TARGETS, 0);
    HRESULT hr = ID3D12Device_CreateRootSignature(device, 0, load_f_cs, sizeof(load_f_cs), &IID_ID3D12RootSignature, (void **)&roots);
    if (FAILED(hr) || !roots)
        give_up("no", "root signature", (UINT)hr);
    c.key = "filler";
    if (!begin(&c))
        give_up("no", "list", 0);
    for (UINT i = 0; i < IN_TABLE; ++i) {
        const UINT dim = shapes[i % ON_WRITE], samples = i == ON_MS || i == ON_MSA ? 4 : 1;
        const Value v = {.f = {77, 77, 77, 77}};
        const View all = {.form = samples > 1 ? DXGI_FORMAT_R32_FLOAT : DXGI_FORMAT_R32_UINT, .dim = dim};
        Image *m = fillers + i;
        if (dim == W_BUFFER ? !make_buffer(&c, m, DXGI_FORMAT_R32_UINT, 256, D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS) :
            !make_image(&c, m, DXGI_FORMAT_R32_UINT, shape_of(DXGI_FORMAT_R32_TYPELESS, dim, 1, samples, samples > 1 ?
                        D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET : D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS, 0), NULL, 0)) {
            say("# missing=filler-%u", i);
            m->res = NULL;
            continue;
        }
        if (samples > 1) {
            to(&c, m, D3D12_RESOURCE_STATE_RENDER_TARGET);
            ID3D12GraphicsCommandList_ClearRenderTargetView(c.list, rtv(&c, m, &all), seventy_seven, 0, NULL);
        } else {
            const D3D12_UNORDERED_ACCESS_VIEW_DESC d = dim == W_BUFFER ? buffer_uav_desc(DXGI_FORMAT_R32_UINT, 0, 0, 64) : uav_desc(m, &all);
            to(&c, m, D3D12_RESOURCE_STATE_UNORDERED_ACCESS);
            clear_uav(&c, m->res, &d, &v, 0, 0, NULL);
        }
        if (i < ON_WRITE)
            to(&c, m, D3D12_RESOURCE_STATE_NON_PIXEL_SHADER_RESOURCE | D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE);
    }
    if (!end(&c))
        give_up("no", "fillers", 0);
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, (ID3D12CommandList **)&c.list);
    if (!wait_gpu())
        give_up("the fence never came behind", "the fillers", 0);
    ID3D12GraphicsCommandList_Release(c.list);
}
