#include "small12.h"

// CopyResource between textures whose texels differ in size is undefined, but it
// neither closes the list with an error nor stops the commands around it.
uint64_t entry(void) {
    const D3D12_DESCRIPTOR_HEAP_TYPE RTV = D3D12_DESCRIPTOR_HEAP_TYPE_RTV;
    static const D3D12_HEAP_PROPERTIES local = {.Type = D3D12_HEAP_TYPE_DEFAULT};
    static const D3D12_RESOURCE_DESC what = {.Dimension = D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width = 64, .Height = 64,
        .DepthOrArraySize = 1, .MipLevels = 1, .Format = DXGI_FORMAT_R16G16B16A16_FLOAT, .SampleDesc = {1, 0}};
    static const float color[4] = {0.2f, 0.4f, 0.6f, 1.0f};
    ID3D12DescriptorHeap *views;
    ID3D12Resource *image, *wide, *read;
    (void)desc;
    if (FAILED(start()) || FAILED(heap_of(RTV, 1, FALSE, &views)) || FAILED(target(&image)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 64 * 256, &read)) ||
        FAILED(ID3D12Device_CreateCommittedResource(dev, &local, 0, &what, D3D12_RESOURCE_STATE_COPY_SOURCE, NULL,
                                                    &IID_ID3D12Resource, (void **)&wide)))
        return 1;
    const D3D12_CPU_DESCRIPTOR_HANDLE rtv = slot_of(views, RTV, 0);
    ID3D12Device_CreateRenderTargetView(dev, image, NULL, rtv);
    transition(list, image, D3D12_RESOURCE_STATE_RENDER_TARGET, D3D12_RESOURCE_STATE_COPY_DEST);
    ID3D12GraphicsCommandList_CopyResource(list, image, wide);
    transition(list, image, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_RENDER_TARGET);
    ID3D12GraphicsCommandList_ClearRenderTargetView(list, rtv, color, 0, NULL);
    read_target(image, read);
    const UINT *texels = finish(read);
    if (!texels)
        return 2;
    return texels[64 * 33 + 7] == 0xff996633 ? 0x51201011 : UINT64_C(0xbad) << 32 | texels[64 * 33 + 7];
}
