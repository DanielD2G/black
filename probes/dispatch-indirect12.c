// Reuse the tile shader and exact pixel oracle from the direct-dispatch probe.
#define BLACK_COMPUTE_QUEUE
#define entry direct_entry
#include "compute12.c"
#undef entry

uint64_t entry(void) {
    int error = setup();
    if (error)
        return error;
    D3D12_INDIRECT_ARGUMENT_DESC action = {.Type = D3D12_INDIRECT_ARGUMENT_TYPE_DISPATCH};
    D3D12_COMMAND_SIGNATURE_DESC sig = {20, 1, &action, 0};
    ID3D12CommandSignature *commands;
    ID3D12Resource *args, *gpu;
    D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    D3D12_RESOURCE_DESC info = {
        .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = 128, .Height = 1, .DepthOrArraySize = 1,
        .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};
    if (FAILED(ID3D12Device_CreateCommandSignature(dev, &sig, NULL, &IID_ID3D12CommandSignature,
                                                   (void **)&commands)) ||
        FAILED(buffer(&args, 128, 1)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &info, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&gpu)))
        return 21;
    bind_resources(0);
    ID3D12GraphicsCommandList_CopyBufferRegion(list, gpu, 8, args, 0, 100);
    transition(gpu, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_INDIRECT_ARGUMENT);
    // Both the zero count and the excluded third row would fill the entire image.
    ID3D12GraphicsCommandList_ExecuteIndirect(list, commands, 1, gpu, 52, gpu, 92);
    ID3D12GraphicsCommandList_ExecuteIndirect(list, commands, 3, gpu, 12, gpu, 88);
    transition(outputs[0], WRITE_STATE, READ_STATE);
    D3D12_TEXTURE_COPY_LOCATION from = {.pResource = outputs[0]};
    D3D12_TEXTURE_COPY_LOCATION to = {.pResource = readback,
        .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT,
        .PlacedFootprint = {0, {RGBA, 64, 64, 1, PITCH}}};
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 22;
    UINT *p;
    if (FAILED(ID3D12Resource_Map(args, 0, NULL, (void **)&p)))
        return 23;
    p[1] = 0; p[2] = p[3] = 1;
    p[6] = 4; p[7] = 8; p[8] = 1;
    p[11] = p[12] = 8; p[13] = 1;
    p[20] = 2; p[21] = 0;
    ID3D12Resource_Unmap(args, 0, NULL);
    if (!submit() || FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&p)))
        return 24;
    for (UINT y = 0; y < 64; ++y)
        for (UINT x = 0; x < 64; ++x) {
            UINT want = x < 32 ? (0xff000000 | ((x & 1) ? 0 : 255) |
                ((x & 2) ? 0xff00 : 0) | ((y & 1) ? 0xff0000 : 0)) : 0;
            if (p[y * (PITCH / 4) + x] != want)
                return 0xed000000 | (y * 64 + x);
        }
    ID3D12Resource_Unmap(readback, 0, NULL);
    if (!restart())
        return 25;
    bind_resources(0);
    transition(outputs[0], READ_STATE, WRITE_STATE);
    ID3D12GraphicsCommandList_ExecuteIndirect(list, commands, 1, gpu, 52, NULL, 0);
    transition(outputs[0], WRITE_STATE, READ_STATE);
    ID3D12GraphicsCommandList_CopyTextureRegion(list, &to, 0, 0, 0, &from, NULL);
    if (FAILED(ID3D12GraphicsCommandList_Close(list)) || !submit() ||
        FAILED(ID3D12Resource_Map(readback, 0, NULL, (void **)&p)))
        return 26;
    uint64_t mismatch = compare(p, 0);
    ID3D12Resource_Unmap(readback, 0, NULL);
    ID3D12Resource_Release(args);
    ID3D12Resource_Release(gpu);
    ID3D12CommandSignature_Release(commands);
    return mismatch ? mismatch : 0xc0121000;
}
