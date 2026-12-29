#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stddef.h>
#include <stdint.h>

_Static_assert(offsetof(ID3D12DeviceVtbl, CreateCommandSignature) == 41 * 8 &&
                   offsetof(ID3D12GraphicsCommandListVtbl, ExecuteIndirect) == 59 * 8 &&
                   sizeof(D3D12_COMMAND_SIGNATURE_DESC) == 24 &&
                   sizeof(D3D12_INDIRECT_ARGUMENT_DESC) == 16,
               "D3D12 indirect command Win64 ABI");

static HRESULT create(ID3D12Device *dev, D3D12_COMMAND_SIGNATURE_DESC *desc,
                      ID3D12CommandSignature **out) {
    return ID3D12Device_CreateCommandSignature(dev, desc, NULL, &IID_ID3D12CommandSignature,
                                               (void **)out);
}

uint64_t entry(void) {
    ID3D12Device *dev;
    if (D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev) != S_OK)
        return 1;
    D3D12_INDIRECT_ARGUMENT_DESC args[2] = {{.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DRAW},
                                           {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH}};
    D3D12_COMMAND_SIGNATURE_DESC desc = {sizeof(D3D12_DRAW_ARGUMENTS), 1, args, 0};
    ID3D12CommandSignature *bad = (ID3D12CommandSignature *)(uintptr_t)1;
    if (ID3D12Device_CreateCommandSignature(dev, &desc, NULL, &IID_ID3D12Fence, (void **)&bad) !=
            E_NOINTERFACE || bad)
        return 2;
    desc.NodeMask = 2;
    if (create(dev, &desc, &bad) != E_INVALIDARG || bad)
        return 3;
    desc.NodeMask = 0;
    desc.NumArgumentDescs = 2;
    desc.ByteStride = 32;
    if (create(dev, &desc, &bad) != E_INVALIDARG || bad)
        return 4;
    desc.NumArgumentDescs = 0;
    if (create(dev, &desc, &bad) != E_INVALIDARG || bad)
        return 5;
    desc.NumArgumentDescs = 1;
    desc.pArgumentDescs = NULL;
    if (create(dev, &desc, &bad) != E_INVALIDARG || bad)
        return 6;
    desc.pArgumentDescs = args;
    const UINT strides[] = {sizeof(D3D12_DRAW_ARGUMENTS), sizeof(D3D12_DRAW_INDEXED_ARGUMENTS),
                            sizeof(D3D12_DISPATCH_ARGUMENTS)};
    ID3D12CommandSignature *signatures[3] = {0};
    for (UINT i = 0; i < 3; ++i) {
        args[0].Type = (D3D12_INDIRECT_ARGUMENT_TYPE)i;
        desc.ByteStride = strides[i] - 4;
        if (create(dev, &desc, &bad) != E_INVALIDARG || bad)
            return 10 + i;
        desc.ByteStride = strides[i] + 1;
        if (create(dev, &desc, &bad) != E_INVALIDARG || bad)
            return 13 + i;
        desc.ByteStride = strides[i] + 4;
        if (create(dev, &desc, NULL) != S_FALSE)
            return 16 + i;
        desc.ByteStride = strides[i];
        if (create(dev, &desc, &signatures[i]) != S_OK || !signatures[i])
            return 19 + i;
        ID3D12Device *parent = NULL;
        IUnknown *identity = NULL;
        ID3D12Pageable *pageable = NULL;
        ID3D12CommandSignature *sig = signatures[i];
        if (ID3D12CommandSignature_QueryInterface(sig, &IID_IUnknown, (void **)&identity) != S_OK ||
            (void *)identity != (void *)sig ||
            IUnknown_QueryInterface(identity, &IID_ID3D12Pageable, (void **)&pageable) != S_OK ||
            (void *)pageable != (void *)sig || ID3D12Pageable_Release(pageable) != 2 ||
            IUnknown_Release(identity) != 1 ||
            ID3D12CommandSignature_QueryInterface(sig, &IID_ID3D12Fence, (void **)&bad) != E_NOINTERFACE || bad ||
            ID3D12CommandSignature_SetName(sig, L"Indirect arguments") != S_OK ||
            ID3D12CommandSignature_GetDevice(sig, &IID_ID3D12Device, (void **)&parent) != S_OK || parent != dev ||
            ID3D12Device_Release(parent) != 2 + i)
            return 22 + i;
    }
    if (signatures[0] == signatures[1] || signatures[0] == signatures[2] || signatures[1] == signatures[2])
        return 25;
    if (ID3D12Device_Release(dev) != 3)
        return 26;
    for (UINT i = 0; i < 3; ++i)
        if (ID3D12CommandSignature_Release(signatures[i]))
            return 27 + i;
    return 0x1d120003;
}
