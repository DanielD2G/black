// Which textures the device takes, asked without making one, and where Direct3D lays their texels out in a buffer.

enum { SHAPES = 17, SINGLES = 14, SETS = 8 };       // The last shapes have samples.
// In the order of SHAPES in tools/matrix12/judge.py: one level and all levels of each, then 2, 4 and 8 samples.
static D3D12_RESOURCE_DESC shape_number(UINT form, UINT i, UINT flags) {
    static const UINT dims[] = {W_1D, W_1DA, W_2D, W_2DA, W_CUBE, W_CUBEA, W_3D};
    return i < SINGLES ? shape_of(form, dims[i / 2], i % 2 ? 0 : 1, 1, flags, 0) : shape_of(form, W_2D, 1, 2u << (i - SINGLES), flags, 0);
}
static UINT levels_in(const D3D12_RESOURCE_DESC *d) { return d->MipLevels ? d->MipLevels : levels_of(d); }
static UINT layers_in_all(const D3D12_RESOURCE_DESC *d) {
    return d->Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D ? 1 : d->DepthOrArraySize;
}
static HRESULT would_make(const D3D12_RESOURCE_DESC *d) {
    const D3D12_HEAP_PROPERTIES own = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    return ID3D12Device_CreateCommittedResource(device, &own, 0, d, D3D12_RESOURCE_STATE_COMMON, NULL, &IID_ID3D12Resource, NULL);
}

static void make_sizes(Cell *c) {
    static const UINT sets[SETS] = {0, 1, 2, 4, 5, 33, 37, 10};
    char text[SHAPES * SETS + 1] = "", *s = text;
    for (UINT i = 0; i < SHAPES; ++i)
        for (UINT k = 0; k < SETS; ++k) {
            const D3D12_RESOURCE_DESC d = shape_number(c->res, i, sets[k]);
            const HRESULT hr = would_make(&d);
            *s++ = SUCCEEDED(hr) ? '0' : hr == DXGI_ERROR_UNSUPPORTED ? '1' : hr == E_INVALIDARG ? '2' : hr == E_OUTOFMEMORY ? '3' : '4';
        }
    *s = 0;
    raw_answer(c, W_sizes, text);
}

// The place of one level of one plane behind `end`, and the new end: as D3DX12GetCopyableFootprints of Microsoft's
// DirectX-Headers works it out. Levels begin at 512 bytes, rows at 256, but at 512 when there are two planes.
static void foot(const Format *f, const D3D12_RESOURCE_DESC *d, UINT level, UINT plane, UINT64 *end, UINT want[8]) {
    const int video = f->code == VIDEO && f->planes > 1, volume = d->Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    const UINT by_x = video ? 2 : f->wide, by_y = video ? f->id == DXGI_FORMAT_P208 ? 1 : 2 : f->high;
    const UINT x = (UINT)d->Width >> level, y = d->Height >> level, z = volume ? d->DepthOrArraySize >> level : 1;
    UINT wide = x ? (x + by_x - 1) / by_x * by_x : by_x, high = y ? (y + by_y - 1) / by_y * by_y : by_y;
    UINT form = f->id, bytes = f->bytes;
    if (video) {
        form = bytes == 1 ? plane ? DXGI_FORMAT_R8G8_TYPELESS : DXGI_FORMAT_R8_TYPELESS :
                            plane ? DXGI_FORMAT_R16G16_TYPELESS : DXGI_FORMAT_R16_TYPELESS;
        bytes <<= plane, wide /= 1 + plane, high /= plane ? by_y : 1;
    } else if (f->planes > 1)
        form = plane ? DXGI_FORMAT_R8_TYPELESS : DXGI_FORMAT_R32_TYPELESS, bytes = plane ? 1 : 4;
    const UINT rows = high / f->high, row = wide / f->wide * bytes, grain = f->planes > 1 ? 512 : 256;
    const UINT pitch = (row + grain - 1) / grain * grain, deep = z ? z : 1, at = (UINT)(*end + 511) & ~511u;
    const UINT all[8] = {at, form, wide, high, deep, pitch, rows, row};
    memcpy(want, all, sizeof(all));
    *end = at + (UINT64)(rows * deep - 1) * pitch + row;
}
static void make_footprints(Cell *c) {
    const Format *f = formats + c->res;
    D3D12_RESOURCE_DESC made[SINGLES];
    UINT count = 0, total = 0, which[SINGLES];
    HRESULT hr = S_OK;                              // Of the first refusal.
    for (UINT i = 0; i < SINGLES; ++i)              // A shape that nobody can make has no place either.
        for (UINT flags = 0; flags <= D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL; flags += D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL) {
            const D3D12_RESOURCE_DESC d = shape_number(c->res, i, flags);
            const HRESULT said = would_make(&d);
            if (FAILED(said)) {
                hr = hr ? hr : said;
                continue;
            }
            total += levels_in(&d) * layers_in_all(&d) * f->planes + 1;
            which[count] = i, made[count++] = d;
            break;
        }
    if (!count) {
        refuse(c, W_footprints, hr, "CreateCommittedResource");
        return;
    }
    Check k;
    open_check(&k, c, W_footprints, total);
    for (UINT i = 0; i < count; ++i) {
        const UINT levels = levels_in(made + i), layers = layers_in_all(made + i), subs = levels * layers * f->planes;
        static D3D12_PLACED_SUBRESOURCE_FOOTPRINT feet[128];
        static UINT rows[COUNT(feet)];
        static UINT64 sizes[COUNT(feet)];
        UINT64 bytes = 0, end = 0;
        memset(feet, 0xcd, sizeof(feet)), memset(rows, 0xcd, sizeof(rows)), memset(sizes, 0xcd, sizeof(sizes));
        ID3D12Device_GetCopyableFootprints(device, made + i, 0, subs, 0, feet, rows, sizes, &bytes);
        for (UINT sub = 0; sub < subs; ++sub) {
            const UINT level = sub % levels, layer = sub / levels % layers, plane = sub / levels / layers;
            const D3D12_SUBRESOURCE_FOOTPRINT *p = &feet[sub].Footprint;
            const UINT is[8] = {(UINT)feet[sub].Offset, p->Format, p->Width, p->Height, p->Depth, p->RowPitch, rows[sub], (UINT)sizes[sub]};
            UINT want[8];
            foot(f, made + i, level, plane, &end, want);
            same(&k, (UINT[5]){which[i], plane, layer, level, 0}, is, want, NULL, 8);
        }
        same(&k, (UINT[5]){which[i], ~0u, ~0u, ~0u, 0}, (UINT[1]){(UINT)bytes}, (UINT[1]){(UINT)end}, NULL, 1);
    }
    close_check(&k, c);
}

// A format that Direct3D 12 does not have for textures, or not for this one. Nothing may end here.
static void make_refused(Cell *c) {
    const D3D12_RESOURCE_DESC d = shape_of(c->res, W_2D, 1, 1, 0, 0);
    if (make_image(c, c->image, 0, d, NULL, 0))
        say(". %u %s", c->number, name_of(W_refused));
}

static void make_make(Cell *c) {
    if (asked(c, W_sizes))
        make_sizes(c);
    if (asked(c, W_footprints))
        make_footprints(c);
    if (asked(c, W_refused))
        make_refused(c);
}

static const Work make_works[] = {{.make = make_make}};
GROUP(make);
#undef LAST_GROUP
#define LAST_GROUP &group_make
