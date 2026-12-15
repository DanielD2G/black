static const D3D12_RESOURCE_DESC buffer = {
    .Dimension = D3D12_RESOURCE_DIMENSION_BUFFER, .Width = BYTES, .Height = 1,
    .DepthOrArraySize = 1, .MipLevels = 1, .SampleDesc = {1, 0}, .Layout = D3D12_TEXTURE_LAYOUT_ROW_MAJOR};

uint64_t entry(void) {
    ID3D12Device *dev;
    if (FAILED(D3D12CreateDevice(NULL, D3D_FEATURE_LEVEL_11_0, &IID_ID3D12Device, (void **)&dev)))
        return 1;
    D3D12_RESOURCE_ALLOCATION_INFO info = ID3D12Device_GetResourceAllocationInfo(dev, 0, 1, &volume);
    if (info.SizeInBytes != ALLOCATION || info.Alignment != 65536)
        return 2;
    D3D12_HEAP_DESC desc = {.SizeInBytes = 8 << 20, .Alignment = 65536,
        .Properties.Type = D3D12_HEAP_TYPE_DEFAULT, .Flags = D3D12_HEAP_FLAG_ALLOW_ONLY_NON_RT_DS_TEXTURES};
#ifdef BLACK_COMMON_UPLOAD
    const D3D12_RESOURCE_STATES initial = D3D12_RESOURCE_STATE_COMMON;
#else
    const D3D12_RESOURCE_STATES initial = D3D12_RESOURCE_STATE_COPY_DEST;
#endif
    ID3D12Heap *heap;
    ID3D12Resource *image, *upload, *read;
    if (FAILED(ID3D12Device_CreateHeap(dev, &desc, &IID_ID3D12Heap, (void **)&heap)) ||
        FAILED(ID3D12Device_CreatePlacedResource(dev, heap, desc.SizeInBytes - info.SizeInBytes, &volume,
            initial, NULL, &IID_ID3D12Resource, (void **)&image)))
        return 3;
    D3D12_RESOURCE_DESC actual = ID3D12Resource_GetDesc(image);
    if (actual.Dimension != volume.Dimension || actual.DepthOrArraySize != volume.DepthOrArraySize ||
        actual.MipLevels != LEVELS ||
        actual.Format != volume.Format || ID3D12Heap_Release(heap) != 0)
        return 4;
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT layouts[LEVELS];
    UINT rows[LEVELS];
    UINT64 row_bytes[LEVELS], total;
    ID3D12Device_GetCopyableFootprints(dev, &volume, 0, LEVELS, 0, layouts, rows, row_bytes, &total);
    if (total != BYTES)
        return 5;
    for (UINT i = 0; i < LEVELS; ++i) {
        const D3D12_SUBRESOURCE_FOOTPRINT *fp = &layouts[i].Footprint;
        UINT width = SIDE >> i;
        UINT size = volume.Format == DXGI_FORMAT_R8_UNORM ? width : 4 * width;
        if (rows[i] != (volume.Format == DXGI_FORMAT_BC7_TYPELESS ? width / 4 : width) || row_bytes[i] != size ||
            fp->Width != width || fp->Height != width || fp->Depth != volume.DepthOrArraySize ||
            fp->RowPitch != ((size + 255) & ~255u) || layouts[i].Offset % 512)
            return 5;
    }
    ID3D12CommandQueue *queue;
    ID3D12CommandAllocator *pool;
    ID3D12GraphicsCommandList *list;
    ID3D12Fence *fence;
    ID3D12DescriptorHeap *views;
    D3D12_COMMAND_QUEUE_DESC direct = {.Type = D3D12_COMMAND_LIST_TYPE_DIRECT};
    D3D12_DESCRIPTOR_HEAP_DESC table = {.Type = D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV, .NumDescriptors = 2};
    D3D12_HEAP_PROPERTIES host = {.Type = D3D12_HEAP_TYPE_UPLOAD};
    D3D12_HEAP_PROPERTIES cpu = {.Type = D3D12_HEAP_TYPE_READBACK};
    if (FAILED(ID3D12Device_CreateCommandQueue(dev, &direct, &IID_ID3D12CommandQueue, (void **)&queue)) ||
        FAILED(ID3D12Device_CreateCommandAllocator(dev, direct.Type, &IID_ID3D12CommandAllocator, (void **)&pool)) ||
        FAILED(ID3D12Device_CreateCommandList(dev, 0, direct.Type, pool, NULL,
                                              &IID_ID3D12GraphicsCommandList, (void **)&list)) ||
        FAILED(ID3D12Device_CreateFence(dev, 0, 0, &IID_ID3D12Fence, (void **)&fence)) ||
        FAILED(ID3D12Device_CreateDescriptorHeap(dev, &table, &IID_ID3D12DescriptorHeap, (void **)&views)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &host, 0, &buffer, D3D12_RESOURCE_STATE_GENERIC_READ,
                                                    NULL, &IID_ID3D12Resource, (void **)&upload)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &cpu, 0, &buffer, D3D12_RESOURCE_STATE_COPY_DEST,
                                                    NULL, &IID_ID3D12Resource, (void **)&read)))
        return 6;
    D3D12_SHADER_RESOURCE_VIEW_DESC srv = {
        .Format = (DXGI_FORMAT)VIEW, .Shader4ComponentMapping = D3D12_DEFAULT_SHADER_4_COMPONENT_MAPPING};
    if (volume.Dimension == D3D12_RESOURCE_DIMENSION_TEXTURE3D) {
        srv.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE3D;
        srv.Texture3D.MipLevels = 1;
    } else {
        srv.ViewDimension = D3D12_SRV_DIMENSION_TEXTURE2D;
        srv.Texture2D.MipLevels = LEVELS;
    }
    D3D12_CPU_DESCRIPTOR_HANDLE slot = ID3D12DescriptorHeap_GetCPUDescriptorHandleForHeapStart(views);
    ID3D12Device_CreateShaderResourceView(dev, image, &srv, slot);
    slot.ptr += ID3D12Device_GetDescriptorHandleIncrementSize(dev, table.Type);
    srv.Format = (DXGI_FORMAT)SRGB;
    if (LEVELS > 1)
        srv.Texture2D.MipLevels = UINT32_MAX;
    ID3D12Device_CreateShaderResourceView(dev, image, &srv, slot);
#ifdef BLACK_VOLUME_UAV
    if (actual.Flags != D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS)
        return 13;
    D3D12_UNORDERED_ACCESS_VIEW_DESC uav = {
        .Format = DXGI_FORMAT_R8_UNORM, .ViewDimension = D3D12_UAV_DIMENSION_TEXTURE3D,
        .Texture3D = {.WSize = SIDE}};
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &uav, slot);
    uav.Texture3D.WSize = UINT32_MAX;
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, &uav, slot);
    ID3D12Device_CreateUnorderedAccessView(dev, image, NULL, NULL, slot);
#endif
    D3D12_RANGE none = {0, 0};
    void *data;
    if (FAILED(ID3D12Resource_Map(upload, 0, &none, &data)))
        return 7;
    for (UINT i = 0; i < LEVELS; ++i) {
        for (UINT y = 0; y < rows[i] * volume.DepthOrArraySize; ++y) {
            UINT *row = (UINT *)((BYTE *)data + layouts[i].Offset + y * layouts[i].Footprint.RowPitch);
            for (UINT x = 0; x < row_bytes[i] / 4; ++x)
                row[x] = pattern(y + i * SIDE, x);
        }
    }
    ID3D12Resource_Unmap(upload, 0, NULL);
    D3D12_TEXTURE_COPY_LOCATION texture = {.pResource = image};
    D3D12_TEXTURE_COPY_LOCATION location = {.pResource = upload, .Type = D3D12_TEXTURE_COPY_TYPE_PLACED_FOOTPRINT};
    ID3D12CommandList *commands[] = {(ID3D12CommandList *)list};
    UINT64 serial = 1;
    for (UINT i = LEVELS; i-- > 0;) {
        texture.SubresourceIndex = i;
#ifdef BLACK_COMMON_UPLOAD
        actual = ID3D12Resource_GetDesc(image);
        ID3D12Device_GetCopyableFootprints(dev, &actual, i, 1, layouts[i].Offset,
                                           &location.PlacedFootprint, NULL, NULL, NULL);
#else
        location.PlacedFootprint = layouts[i];
#endif
#ifdef BLACK_MIP_INVALID
        texture.SubresourceIndex = LEVELS;
#endif
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &texture, 0, 0, 0, &location, NULL);
    }
#ifdef BLACK_COMMON_UPLOAD
    // A non-simultaneous texture promoted to COPY_DEST on a direct queue retains that state.
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 11;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, serial)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL)) ||
        ID3D12Fence_GetCompletedValue(fence) != serial ||
        FAILED(ID3D12CommandAllocator_Reset(pool)) ||
        FAILED(ID3D12GraphicsCommandList_Reset(list, pool, NULL)))
        return 12;
    ++serial;
#endif
#ifndef BLACK_MISSING_BARRIER
    D3D12_RESOURCE_BARRIER barrier = {.Type = D3D12_RESOURCE_BARRIER_TYPE_TRANSITION,
        .Transition = {image, D3D12_RESOURCE_BARRIER_ALL_SUBRESOURCES,
                       D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE}};
#ifdef BLACK_COMMON_UPLOAD
    barrier.Transition.StateAfter |= D3D12_RESOURCE_STATE_PIXEL_SHADER_RESOURCE;
#endif
    ID3D12GraphicsCommandList_ResourceBarrier(list, 1, &barrier);
#endif
    location.pResource = read;
    for (UINT i = 0; i < LEVELS; ++i) {
        texture.SubresourceIndex = i;
        location.PlacedFootprint = layouts[i];
        ID3D12GraphicsCommandList_CopyTextureRegion(list, &location, 0, 0, 0, &texture, NULL);
    }
    if (FAILED(ID3D12GraphicsCommandList_Close(list)))
        return 8;
    ID3D12CommandQueue_ExecuteCommandLists(queue, 1, commands);
    if (FAILED(ID3D12CommandQueue_Signal(queue, fence, serial)) ||
        FAILED(ID3D12Fence_SetEventOnCompletion(fence, serial, NULL)) ||
        FAILED(ID3D12Resource_Map(read, 0, NULL, &data)))
        return 9;
    UINT checked = 0;
    for (UINT i = 0; i < LEVELS; ++i) {
        for (UINT y = 0; y < rows[i] * volume.DepthOrArraySize; ++y) {
            const UINT *row = (const UINT *)((BYTE *)data + layouts[i].Offset + y * layouts[i].Footprint.RowPitch);
            for (UINT x = 0; x < row_bytes[i] / 4; ++x, ++checked)
                if (row[x] != pattern(y + i * SIDE, x))
                    return 0xee000000u | checked;
        }
    }
    ID3D12Resource_Unmap(read, 0, &none);
    ID3D12GraphicsCommandList_Release(list);
    ID3D12DescriptorHeap_Release(views);
    ID3D12Resource_Release(upload);
    ID3D12Resource_Release(read);
    ID3D12Fence_Release(fence);
    ID3D12CommandAllocator_Release(pool);
    ID3D12CommandQueue_Release(queue);
    if (ID3D12Resource_Release(image) != 0 || ID3D12Device_Release(dev) != 0)
        return 10;
    return 0x12000000u | checked;
}
