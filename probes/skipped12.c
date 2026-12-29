#include "small12.h"

// A program resolves its whole timestamp heap although it wrote only some of the
// slots. The others read as zeros, over whatever the buffer held.
uint64_t entry(void) {
    enum { COUNT = 6 };
    const D3D12_QUERY_HEAP_DESC what = {D3D12_QUERY_HEAP_TYPE_TIMESTAMP, COUNT, 0};
    ID3D12Resource *upload, *result, *read;
    ID3D12QueryHeap *queries;
    void *mapped;
    (void)desc;
    if (FAILED(start()) || FAILED(ID3D12Device_CreateQueryHeap(dev, &what, &IID_ID3D12QueryHeap, (void **)&queries)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_UPLOAD, 256, &upload)) || FAILED(buffer(D3D12_HEAP_TYPE_DEFAULT, 256, &result)) ||
        FAILED(buffer(D3D12_HEAP_TYPE_READBACK, 256, &read)) || FAILED(ID3D12Resource_Map(upload, 0, NULL, &mapped)))
        return 1;
    for (UINT i = 0; i < 64; ++i)
        ((UINT *)mapped)[i] = 0xaaaaaaaa;
    ID3D12GraphicsCommandList_CopyResource(list, result, upload);
    ID3D12GraphicsCommandList_EndQuery(list, queries, D3D12_QUERY_TYPE_TIMESTAMP, 0);
    ID3D12GraphicsCommandList_EndQuery(list, queries, D3D12_QUERY_TYPE_TIMESTAMP, 3);
    ID3D12GraphicsCommandList_ResolveQueryData(list, queries, D3D12_QUERY_TYPE_TIMESTAMP, 0, COUNT, result, 8);
    transition(list, result, D3D12_RESOURCE_STATE_COPY_DEST, D3D12_RESOURCE_STATE_COPY_SOURCE);
    ID3D12GraphicsCommandList_CopyResource(list, read, result);
    const UINT64 *ticks = (const UINT64 *)finish(read);
    if (!ticks)
        return 2;
    for (UINT i = 0; i < COUNT + 2; ++i) {
        const UINT64 kept = UINT64_C(0xaaaaaaaaaaaaaaaa), value = ticks[i];
        const int written = i == 1 || i == 4, outside = i == 0 || i == COUNT + 1;
        if (outside ? value != kept : written ? !value || value == kept : value != 0)
            return UINT64_C(0xbad) << 48 | i;
    }
    return 0x51201010;
}
