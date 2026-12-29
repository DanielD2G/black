#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

#define TEX(w,h,d,m,f) { .Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE2D, .Width=(w), .Height=(h), \
    .DepthOrArraySize=(d), .MipLevels=(m), .Format=DXGI_FORMAT_##f, .SampleDesc={1,0} }
#define COPY(desc,first,n,base) ID3D12Device_GetCopyableFootprints(dev, &(desc), first, n, base, placed, rows, sizes, &total)
#define SIZE(desc,n) ID3D12Device_GetResourceAllocationInfo(dev,0,n,&(desc))

_Static_assert(sizeof(D3D12_RESOURCE_DESC)==56 && sizeof(D3D12_PLACED_SUBRESOURCE_FOOTPRINT)==32, "D3D12 Win64 ABI");

uint64_t entry(void) {
    ID3D12Device *dev=NULL;
    if (D3D12CreateDevice(NULL,D3D_FEATURE_LEVEL_11_0,&IID_ID3D12Device,(void**)&dev)!=S_OK || !dev)
        return 1;
    D3D12_PLACED_SUBRESOURCE_FOOTPRINT placed[8];
    UINT rows[8];
    UINT64 sizes[8], total;
    D3D12_RESOURCE_DESC buf = {
        .Dimension=D3D12_RESOURCE_DIMENSION_BUFFER, .Width=513, .Height=1,
        .DepthOrArraySize=1, .MipLevels=1, .SampleDesc={1,0}, .Layout=D3D12_TEXTURE_LAYOUT_ROW_MAJOR
    };
    COPY(buf,0,1,37);
    if (placed[0].Offset!=37 || placed[0].Footprint.Width!=513 || placed[0].Footprint.Format ||
        placed[0].Footprint.RowPitch!=768 || rows[0]!=1 || sizes[0]!=513 || total!=513)
        return 2;
    D3D12_RESOURCE_DESC rgba = TEX(67,7,2,3,R8G8B8A8_UNORM);
    COPY(rgba,1,3,37);
    if (placed[0].Offset!=37 || placed[1].Offset!=1061 || placed[2].Offset!=1573 ||
        rows[0]!=3 || rows[1]!=1 || rows[2]!=7 || sizes[0]!=132 || sizes[1]!=64 ||
        sizes[2]!=268 || placed[2].Footprint.RowPitch!=512 || total!=4876)
        return 3;
    D3D12_RESOURCE_DESC bc1 = TEX(13,9,2,0,BC1_UNORM);
    COPY(bc1,0,8,512);
    if (placed[0].Footprint.Width!=16 || placed[0].Footprint.Height!=12 || sizes[0]!=32 ||
        placed[1].Footprint.Width!=8 || rows[0]!=3 || rows[1]!=1 || rows[7]!=1 ||
        sizes[1]!=16 || sizes[2]!=8 || placed[7].Footprint.Height!=4 ||
        placed[4].Offset!=3072 || placed[7].Offset!=5120 || total!=4616)
        return 4;
    static const DXGI_FORMAT formats[] = {DXGI_FORMAT_BC1_UNORM_SRGB,DXGI_FORMAT_BC2_UNORM,
        DXGI_FORMAT_BC3_UNORM,DXGI_FORMAT_BC4_SNORM,DXGI_FORMAT_BC5_UNORM,
        DXGI_FORMAT_BC6H_SF16,DXGI_FORMAT_BC7_UNORM_SRGB};
    for (unsigned i=0;i<7;i++) {
        D3D12_RESOURCE_DESC bc = TEX(12,8,1,1,BC1_UNORM);
        bc.Format=formats[i];
        COPY(bc,0,1,0);
        UINT bytes = i==0 || i==3 ? 24 : 48;
        if (sizes[0]!=bytes || rows[0]!=2 || total!=256+bytes ||
            placed[0].Footprint.Format!=formats[i] || placed[0].Footprint.RowPitch!=256)
            return 5;
    }
    D3D12_RESOURCE_DESC volume = TEX(9,5,3,0,R8G8B8A8_UNORM);
    volume.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE3D;
    COPY(volume,0,4,0);
    if (placed[0].Footprint.Depth!=3 || placed[1].Footprint.Depth!=1 ||
        placed[1].Offset!=4096 || rows[0]!=5 || sizes[0]!=36 || total!=5124)
        return 6;
    D3D12_RESOURCE_DESC line = TEX(257,1,3,0,R8_UNORM);
    line.Dimension=D3D12_RESOURCE_DIMENSION_TEXTURE1D;
    ID3D12Device_GetCopyableFootprints(dev,&line,8,2,0,NULL,NULL,NULL,&total);
    if (total!=769) return 7;
    D3D12_RESOURCE_DESC small = TEX(32,32,3,1,R8G8B8A8_UNORM);
    small.Alignment=4096;
    D3D12_RESOURCE_ALLOCATION_INFO alloc=SIZE(small,1);
    if (alloc.SizeInBytes<12288 || alloc.Alignment!=4096) return 8;
    buf.Width=65537;
    alloc=SIZE(buf,1);
    if (alloc.SizeInBytes!=131072 || alloc.Alignment!=65536) return 9;
    D3D12_RESOURCE_DESC combo[3]={small,rgba,small};
    combo[1].DepthOrArraySize=1;
    combo[1].MipLevels=1;
    combo[1].Flags=D3D12_RESOURCE_FLAG_ALLOW_RENDER_TARGET;
    combo[1].SampleDesc.Count=4;
    alloc=SIZE(combo[0],3);
    if (alloc.SizeInBytes<12*1024*1024 || alloc.Alignment!=4*1024*1024) return 10;
    combo[0]=combo[1];
    combo[1]=small;
    alloc=SIZE(combo[0],3);
    if (alloc.SizeInBytes<8*1024*1024 || alloc.Alignment!=4*1024*1024) return 11;
    D3D12_RESOURCE_DESC invalid=small;
    invalid.Width=1024;
    invalid.Height=1024;
    alloc=SIZE(invalid,1);
    if (alloc.SizeInBytes!=UINT64_MAX || alloc.Alignment!=65536) return 12;
    invalid=rgba;
    invalid.MipLevels=16;
    rows[0]=0x12345678;
    COPY(invalid,0,1,0);
    if (total!=UINT64_MAX || rows[0]!=UINT32_MAX || SIZE(invalid,1).SizeInBytes!=UINT64_MAX)
        return 13;
    rows[0]=0x12345678;
    COPY(rgba,5,2,0);
    if (total!=UINT64_MAX || rows[0]!=UINT32_MAX) return 14;
    COPY(rgba,0,1,UINT64_MAX-1);
    // Offsets wrap. The size does not depend on them.
    if (total!=3340 || rows[0]!=7 || placed[0].Offset!=UINT64_MAX-1) return 15;
    invalid=buf;
    invalid.Width=0;
    COPY(invalid,0,1,0);
    if (total!=UINT64_MAX || SIZE(invalid,1).SizeInBytes!=UINT64_MAX) return 16;
    if (ID3D12Device_GetResourceAllocationInfo(dev,2,1,&rgba).SizeInBytes!=UINT64_MAX) return 17;
    if (ID3D12Device_Release(dev)) return 18;
    return 42;
}
