#define COBJMACROS
#include <d3d11.h>
#include <stdint.h>
#include "shaders.h"

// Compares the integer work, the group memory and the typed reads of compute shaders
// with the same computation in C.
#define RES(p) ((ID3D11Resource *)(p))
enum { CASES = 64, LANES = 64, SIDE = 32, PAGE = 64 };

static ID3D11Device *dev;
static ID3D11DeviceContext *ctx;

static ID3D11Buffer *buffer(UINT bind, UINT stride, UINT size, const void *init) {
    D3D11_BUFFER_DESC desc = {.ByteWidth = size, .BindFlags = bind, .StructureByteStride = stride,
        .MiscFlags = D3D11_RESOURCE_MISC_BUFFER_STRUCTURED};
    D3D11_SUBRESOURCE_DATA data = {.pSysMem = init};
    ID3D11Buffer *made;
    return SUCCEEDED(ID3D11Device_CreateBuffer(dev, &desc, init ? &data : NULL, &made)) ? made : NULL;
}

static void dispatch(ID3D11ComputeShader *cs, ID3D11ShaderResourceView *input,
                     ID3D11UnorderedAccessView *first, ID3D11UnorderedAccessView *second, UINT x, UINT y) {
    ID3D11UnorderedAccessView *views[2] = {first, second}, *none[2] = {NULL, NULL};
    ID3D11ShaderResourceView *empty = NULL;
    ID3D11DeviceContext_CSSetShader(ctx, cs, NULL, 0);
    ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 1, &input);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 2, views, NULL);
    ID3D11DeviceContext_Dispatch(ctx, x, y, 1);
    ID3D11DeviceContext_CSSetUnorderedAccessViews(ctx, 0, 2, none, NULL);
    ID3D11DeviceContext_CSSetShaderResources(ctx, 0, 1, &empty);
}

// Copies the words of a buffer through an image, which the processor can read.
static const UINT *spill(ID3D11Buffer *from, UINT stride) {
    static UINT words[PAGE * PAGE];
    D3D11_TEXTURE2D_DESC desc = {.Width = PAGE, .Height = PAGE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_UNORDERED_ACCESS};
    const void *code = stride == 8 ? spill8_cs : stride == 16 ? spill16_cs : spill64_cs;
    SIZE_T bytes = stride == 8 ? sizeof(spill8_cs) : stride == 16 ? sizeof(spill16_cs) : sizeof(spill64_cs);
    ID3D11Texture2D *page, *stage;
    ID3D11ShaderResourceView *input;
    ID3D11UnorderedAccessView *view;
    ID3D11ComputeShader *cs;
    D3D11_MAPPED_SUBRESOURCE map;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &page)))
        return NULL;
    desc.BindFlags = 0;
    desc.Usage = D3D11_USAGE_STAGING;
    desc.CPUAccessFlags = D3D11_CPU_ACCESS_READ;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &stage)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(from), NULL, &input)) ||
        FAILED(ID3D11Device_CreateUnorderedAccessView(dev, RES(page), NULL, &view)) ||
        FAILED(ID3D11Device_CreateComputeShader(dev, code, bytes, NULL, &cs)))
        return NULL;
    dispatch(cs, input, view, NULL, PAGE / 8, PAGE / 8);
    ID3D11DeviceContext_CopyResource(ctx, RES(stage), RES(page));
    if (FAILED(ID3D11DeviceContext_Map(ctx, RES(stage), 0, D3D11_MAP_READ, 0, &map)))
        return NULL;
    for (UINT i = 0; i < PAGE * PAGE; ++i)
        words[i] = ((const UINT *)((const BYTE *)map.pData + i / PAGE * map.RowPitch))[i % PAGE];
    ID3D11DeviceContext_Unmap(ctx, RES(stage), 0);
    return words;
}

// Runs a kernel that writes `size` bytes and returns them.
static const void *run(const void *code, SIZE_T bytes, ID3D11ShaderResourceView *input,
                       ID3D11UnorderedAccessView *image, UINT stride, UINT size, UINT groups) {
    ID3D11Buffer *out = buffer(D3D11_BIND_UNORDERED_ACCESS | D3D11_BIND_SHADER_RESOURCE, stride, size, NULL);
    ID3D11UnorderedAccessView *view;
    ID3D11ComputeShader *cs;
    if (!out || FAILED(ID3D11Device_CreateUnorderedAccessView(dev, RES(out), NULL, &view)) ||
        FAILED(ID3D11Device_CreateComputeShader(dev, code, bytes, NULL, &cs)))
        return NULL;
    dispatch(cs, input, image ? image : view, image ? view : NULL, groups, groups);
    return spill(out, stride);
}

static UINT field(UINT width, UINT offset, UINT value) {
    width &= 31;
    offset &= 31;
    return !width ? 0 : width + offset < 32 ? value << (32 - width - offset) >> (32 - width) : value >> offset;
}

static UINT signed_field(UINT width, UINT offset, UINT value) {
    UINT bits = field(width, offset, value);
    width &= 31;
    offset &= 31;
    if (!width)
        return 0;
    // A field that passes the top bit ends there.
    UINT top = width + offset < 32 ? width : 32 - offset;
    return top < 32 && bits >> (top - 1) & 1 ? bits | ~0u << top : bits;
}

static UINT insert(UINT width, UINT offset, UINT value, UINT base) {
    UINT mask = ((1u << (width & 31)) - 1) << (offset & 31);
    return (value << (offset & 31) & mask) | (base & ~mask);
}

static UINT leading(UINT value) {
    for (UINT i = 0; i < 32; ++i)
        if (value >> (31 - i) & 1)
            return i;
    return ~0u;
}

static UINT fields(void) {
    static const UINT widths[] = {0, 1, 5, 11, 31, 32, 37, 0xffffffff}, offsets[] = {0, 1, 5, 21, 31, 32, 40, 0xffffffff};
    static const UINT values[] = {0, 1, 0x80000000, 0xffffffff, 0x00f0a500, 0xfffffffe, 0x7fffffff, 0x80f01234};
    static UINT in[CASES][4];
    for (UINT i = 0; i < CASES; ++i) {
        in[i][0] = widths[i % 8];
        in[i][1] = offsets[(i / 8 + i) % 8];
        in[i][2] = values[(i / 8 * 3 + i) % 8];
        in[i][3] = values[(i / 8 + 5 * i) % 8];
    }
    ID3D11Buffer *source = buffer(D3D11_BIND_SHADER_RESOURCE, 16, sizeof(in), in);
    ID3D11ShaderResourceView *view;
    if (!source || FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(source), NULL, &view)))
        return 1;
    const UINT *out = run(field_cs, sizeof(field_cs), view, NULL, 64, CASES * 64, 1);
    if (!out)
        return 2;
    for (UINT i = 0; i < CASES; ++i, out += 16) {
        UINT width = in[i][0], offset = in[i][1], value = in[i][2], base = in[i][3], bits = 0, turned = 0, low = ~0u;
        for (UINT j = 0; j < 32; ++j) {
            bits += value >> j & 1;
            turned |= (value >> j & 1) << (31 - j);
            if (low == ~0u && value >> j & 1)
                low = j;
        }
        UINT want[16] = {
            field(width, offset, value), signed_field(width, offset, value), insert(width, offset, value, base),
            (int32_t)value < (int32_t)base ? ~0u : 0,
            low, leading(value), leading((int32_t)value < 0 ? ~value : value), bits,
            turned, base ? value / base : ~0u, base ? value % base : ~0u, value % 7,
            offset & 31, -(offset & 31), value - offset, value == -base ? ~0u : 0};
        for (UINT j = 0; j < 16; ++j)
            if (out[j] != want[j])
                return 0x1000 + i * 16 + j;
    }
    return 0;
}

static UINT groups(void) {
    const UINT(*out)[2] = run(group_cs, sizeof(group_cs), NULL, NULL, 8, LANES * 8, 1);
    if (!out)
        return 1;
    for (UINT i = 0; i < LANES; ++i) {
        UINT sum = (i + 3) % LANES, turn = 0;
        while (turn < i) {
            if ((++turn & 3) == 2)
                continue;
            UINT cell = (i + turn) % LANES;
            sum += 3 * 5 * cell + 7 * cell;
            switch (turn & 7) {
            case 1:
            case 5:
                sum ^= 0x55;
                break;
            case 3:
                sum += sum & 1 ? 9 : 2;
                break;
            default:
                ++sum;
            }
            if (sum >= 9000)
                break;
        }
        if (out[i][0] != sum || out[i][1] != turn)
            return 0x2000 + i;
    }
    return 0;
}

static UINT array_reads(void) {
    const UINT pixels[] = {0xff0000ff, 0xff00ff00};
    D3D11_SUBRESOURCE_DATA data[2] = {{&pixels[0], 4, 0}, {&pixels[1], 4, 0}};
    D3D11_TEXTURE2D_DESC desc = {.Width = 1, .Height = 1, .MipLevels = 1, .ArraySize = 2,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    ID3D11Texture2D *texture;
    ID3D11ShaderResourceView *view;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, data, &texture)) ||
        FAILED(ID3D11Device_CreateShaderResourceView(dev, RES(texture), NULL, &view)))
        return 1;
    const float *out = run(array_cs, sizeof(array_cs), view, NULL, 16, 48, 1);
    if (!out)
        return 2;
    for (UINT i = 0; i < 12; ++i)
        if (out[i] != (float)(i == 0 || i == 3 || i == 5 || i == 7))
            return 3 + i;
    return 0;
}

static UINT images(void) {
    D3D11_TEXTURE2D_DESC desc = {.Width = SIDE, .Height = SIDE, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R8G8B8A8_UNORM, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_UNORDERED_ACCESS};
    ID3D11Texture2D *texture;
    ID3D11UnorderedAccessView *view;
    ID3D11ComputeShader *tile;
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, NULL, &texture)) ||
        FAILED(ID3D11Device_CreateUnorderedAccessView(dev, RES(texture), NULL, &view)) ||
        FAILED(ID3D11Device_CreateComputeShader(dev, tile_cs, sizeof(tile_cs), NULL, &tile)))
        return 1;
    dispatch(tile, NULL, view, NULL, 2, 4);
    const float(*out)[4] = run(image_cs, sizeof(image_cs), NULL, view, 16, SIDE * SIDE * 16, SIDE / 8);
    if (!out)
        return 2;
    for (UINT i = 0; i < SIDE * SIDE; ++i) {
        // Texels outside the view read zero, and so do the unpainted ones. The kernel swaps
        // red and blue.
        UINT x = i % SIDE + 8, y = i / SIDE - 4;
        int painted = x < 16 && y < SIDE;
        float want[4] = {painted && y & 1, painted && x & 2, painted && !(x & 1), painted};
        for (UINT j = 0; j < 4; ++j)
            if (out[i][j] != want[j])
                return 0x3000 + i;
    }
    return 0;
}

static UINT image_atomics(void) {
    D3D11_TEXTURE2D_DESC desc = {.Width = LANES + 1, .Height = 1, .MipLevels = 1, .ArraySize = 1,
        .Format = DXGI_FORMAT_R32_UINT, .SampleDesc = {1, 0}, .BindFlags = D3D11_BIND_UNORDERED_ACCESS};
    ID3D11Texture2D *texture;
    ID3D11UnorderedAccessView *view;
    static const UINT zero[LANES + 1] = {0};
    D3D11_SUBRESOURCE_DATA init = {zero, sizeof(zero), 0};
    if (FAILED(ID3D11Device_CreateTexture2D(dev, &desc, &init, &texture)) ||
        FAILED(ID3D11Device_CreateUnorderedAccessView(dev, RES(texture), NULL, &view)))
        return 1;
    const UINT *out = run(image_atomic_cs, sizeof(image_atomic_cs), NULL, view, 8, LANES * 8, 1);
    if (!out) return 2;
    uint64_t seen = 0;
    for (UINT i = 0; i < LANES; ++i) {
        if (out[2 * i] >= LANES || out[2 * i + 1] != 0x80000000u + (i < 33 ? i : 33))
            return 3;
        seen |= UINT64_C(1) << out[2 * i];
    }
    return seen == UINT64_MAX ? 0 : 4;
}

static UINT atomics(void) {
    static const UINT init[2 * LANES + 1][2] = {{0, 1}};
    ID3D11Buffer *out = buffer(D3D11_BIND_UNORDERED_ACCESS | D3D11_BIND_SHADER_RESOURCE, 8, sizeof(init), init);
    ID3D11UnorderedAccessView *view;
    ID3D11ComputeShader *cs;
    if (!out || FAILED(ID3D11Device_CreateUnorderedAccessView(dev, RES(out), NULL, &view)) ||
        FAILED(ID3D11Device_CreateComputeShader(dev, atomic_cs, sizeof(atomic_cs), NULL, &cs)))
        return 1;
    dispatch(cs, NULL, view, NULL, 1, 1);
    const UINT *data = spill(out, 8);
    if (!data || data[0] != LANES || data[1] != 0x80000000u + LANES - 1)
        return 2;
    uint64_t seen = 0;
    for (UINT i = 1; i <= LANES; ++i) {
        if (data[2 * i] >= LANES || data[2 * i + 1] != 13 ||
            data[2 * (i + LANES)] != 7 || data[2 * (i + LANES) + 1] != 13)
            return 3;
        seen |= UINT64_C(1) << data[2 * i];
    }
    return seen == UINT64_MAX ? 0 : 4;
}

uint64_t entry(void) {
    if (FAILED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, 0, NULL, 0, D3D11_SDK_VERSION, &dev, NULL, &ctx)))
        return 1;
    UINT error = array_reads();
    if (error)
        return 0x70000 + error;
    error = fields();
    if (error)
        return 0x10000 + error;
    error = groups();
    if (error)
        return 0x20000 + error;
    const UINT *cells = run(indexed_cs, sizeof(indexed_cs), NULL, NULL, 8, LANES * 8, 1);
    if (!cells)
        return 0x50000;
    for (UINT i = 0; i < LANES; ++i)
        if (cells[2 * i] != (i & 1 ? 100 : i) || cells[2 * i + 1] != (i & 1 ? i : 101))
            return 0x50001 + i;
    cells = run(raw_group_cs, sizeof(raw_group_cs), NULL, NULL, 8, LANES * 8, 1);
    if (!cells)
        return 0x60000;
    for (UINT i = 0; i < LANES; ++i)
        if (cells[2 * i] != LANES - 1 - i || cells[2 * i + 1])
            return 0x60001 + i;
    error = atomics();
    if (error)
        return 0x40000 + error;
    error = image_atomics();
    if (error)
        return 0x70000 + error;
    error = images();
    return error ? 0x30000 + error : 0xcc110300;
}
