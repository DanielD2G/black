#define INITGUID
#define COBJMACROS
#define WIDL_C_INLINE_WRAPPERS
#include <d3d12.h>
#include <stdint.h>

static const D3D_FEATURE_LEVEL levels[]={
    D3D_FEATURE_LEVEL_12_1,D3D_FEATURE_LEVEL_12_0,D3D_FEATURE_LEVEL_11_0
};
#define CHECK(dev,feature,arg) ID3D12Device_CheckFeatureSupport(dev,D3D12_FEATURE_##feature,&(arg),sizeof(arg))
#define CREATE(level,out) D3D12CreateDevice(NULL,level,&IID_ID3D12Device,(void**)(out))

uint64_t entry(void) {
    ID3D12Device *dev=(ID3D12Device*)1,*second=NULL;
    if(CREATE(levels[0],&dev)!=DXGI_ERROR_UNSUPPORTED || dev)return 1;
#ifdef EXPECT_EXPERIMENT
    if(CREATE(levels[1],NULL)!=S_FALSE)return 2;
    if(CREATE(levels[1],&dev)!=S_OK||!dev)return 3;
#else
    if(CREATE(levels[1],NULL)!=DXGI_ERROR_UNSUPPORTED)return 4;
    if(CREATE(levels[1],&dev)!=DXGI_ERROR_UNSUPPORTED||dev)return 5;
    if(CREATE(levels[2],NULL)!=S_FALSE)return 6;
    if(CREATE(levels[2],&dev)!=S_OK||!dev)return 7;
#endif
    if(CREATE(levels[2],&second)!=S_OK||second!=dev||ID3D12Device_Release(second)!=1)return 8;
    if(D3D12CreateDevice(NULL,levels[2],&IID_ID3D12Fence,(void**)&second)!=E_NOINTERFACE||second)return 9;
    D3D12_FEATURE_DATA_FEATURE_LEVELS f={3,levels,0};
    if(CHECK(dev,FEATURE_LEVELS,f)!=S_OK||f.MaxSupportedFeatureLevel!=levels[2])return 10;
    f.MaxSupportedFeatureLevel=0;
    if(CHECK(dev,FEATURE_LEVELS,f)!=S_OK||f.MaxSupportedFeatureLevel!=levels[2])return 10;
    f.NumFeatureLevels=2;
    if(CHECK(dev,FEATURE_LEVELS,f)!=DXGI_ERROR_UNSUPPORTED || f.MaxSupportedFeatureLevel)return 11;
    f.NumFeatureLevels=0;
    if(CHECK(dev,FEATURE_LEVELS,f)!=E_INVALIDARG)return 12;
    D3D12_FEATURE_DATA_ARCHITECTURE1 a={.NodeIndex=1};
    if(CHECK(dev,ARCHITECTURE1,a)!=E_INVALIDARG)return 13;
    a.NodeIndex=0;
    if(CHECK(dev,ARCHITECTURE1,a)!=S_OK || a.CacheCoherentUMA || a.IsolatedMMU)return 14;
    D3D12_FEATURE_DATA_ROOT_SIGNATURE sig={D3D_ROOT_SIGNATURE_VERSION_1_1};
    if(CHECK(dev,ROOT_SIGNATURE,sig)!=S_OK||sig.HighestVersion!=D3D_ROOT_SIGNATURE_VERSION_1_1)return 15;
    D3D12_FEATURE_DATA_FORMAT_SUPPORT fmt={.Format=DXGI_FORMAT_R8G8B8A8_UNORM};
    // Each format needs some bits and must lack others. The rest depends on the device.
    const UINT textures = D3D12_FORMAT_SUPPORT1_TEXTURE2D | D3D12_FORMAT_SUPPORT1_TEXTURE3D;
    const UINT sampled = D3D12_FORMAT_SUPPORT1_SHADER_LOAD | D3D12_FORMAT_SUPPORT1_SHADER_SAMPLE;
    const UINT drawn = D3D12_FORMAT_SUPPORT1_RENDER_TARGET | D3D12_FORMAT_SUPPORT1_BLENDABLE;
    const UINT stored = D3D12_FORMAT_SUPPORT1_TYPED_UNORDERED_ACCESS_VIEW;
    const UINT depth = D3D12_FORMAT_SUPPORT1_DEPTH_STENCIL;
    const UINT msaa = D3D12_FORMAT_SUPPORT1_MULTISAMPLE_RENDERTARGET | D3D12_FORMAT_SUPPORT1_MULTISAMPLE_RESOLVE;
    D3D12_FEATURE_DATA_MULTISAMPLE_QUALITY_LEVELS quality={.Format=fmt.Format,.SampleCount=4};
#define SUPPORT(needs, lacks) (CHECK(dev,FORMAT_SUPPORT,fmt) == S_OK && (fmt.Support1 & (needs)) == (needs) && !(fmt.Support1 & (lacks)))
    if (CHECK(dev,MULTISAMPLE_QUALITY_LEVELS,quality) != S_OK || quality.NumQualityLevels > 1) return 45;
    UINT samples = quality.NumQualityLevels ? msaa : 0;
    if (!SUPPORT(textures | sampled | drawn | stored | samples, depth | (msaa ^ samples)) ||
        fmt.Support2 != D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE) return 16;
    fmt.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    quality.Format = fmt.Format;
    quality.NumQualityLevels = UINT_MAX;
    if (CHECK(dev,MULTISAMPLE_QUALITY_LEVELS,quality) != S_OK || quality.NumQualityLevels > 1) return 46;
    samples = quality.NumQualityLevels ? msaa : 0;
    if (!SUPPORT(textures | sampled | drawn | samples, depth | stored | (msaa ^ samples)) || fmt.Support2) return 31;
    const DXGI_FORMAT srgb[] = {DXGI_FORMAT_R8G8B8A8_UNORM_SRGB, DXGI_FORMAT_B8G8R8A8_UNORM_SRGB};
    for (UINT i = 0; i < 2; ++i) {
        D3D12_FEATURE_DATA_MULTISAMPLE_QUALITY_LEVELS q = {.Format = srgb[i], .SampleCount = 4};
        if (CHECK(dev,MULTISAMPLE_QUALITY_LEVELS,q) != S_OK || q.NumQualityLevels > 1) return 48 + i;
        fmt.Format = srgb[i];
        samples = q.NumQualityLevels ? msaa : 0;
        if (!SUPPORT(textures | sampled | drawn | samples, depth | stored | (msaa ^ samples)) || fmt.Support2)
            return i ? 41 : 32;
    }
    // Resources of these formats take unordered access, so their views do too.
    const DXGI_FORMAT stores[] = {DXGI_FORMAT_R11G11B10_FLOAT, DXGI_FORMAT_R16G16_FLOAT, DXGI_FORMAT_R16_FLOAT,
                                  DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R32_FLOAT, DXGI_FORMAT_R16G16B16A16_FLOAT};
    for (UINT i = 0; i < sizeof(stores) / sizeof(*stores); ++i) {
        fmt.Format = stores[i];
        if (!SUPPORT(stored, 0) || !(fmt.Support2 & D3D12_FORMAT_SUPPORT2_UAV_TYPED_STORE))
            return 0x80 + i;
    }
    fmt.Format = DXGI_FORMAT_B8G8R8A8_TYPELESS;
    if (!SUPPORT(textures, sampled | drawn | depth | stored | msaa) || fmt.Support2) return 44;
    fmt.Format = DXGI_FORMAT_R8G8B8A8_TYPELESS;
    if (!SUPPORT(textures, sampled | drawn | depth | stored | msaa) || fmt.Support2) return 43;
    // A device reads BC7 through all of its formats or through none.
    fmt.Format=DXGI_FORMAT_BC7_UNORM;
    if(!SUPPORT(0, drawn | depth | stored | msaa) || fmt.Support2) return 17;
    const UINT bc7 = fmt.Support1;
    if (bc7 && (bc7 & (D3D12_FORMAT_SUPPORT1_TEXTURE2D | sampled)) != (D3D12_FORMAT_SUPPORT1_TEXTURE2D | sampled)) return 17;
    fmt.Format=DXGI_FORMAT_BC7_UNORM_SRGB;
    if(CHECK(dev,FORMAT_SUPPORT,fmt)!=S_OK || fmt.Support1!=bc7 || fmt.Support2)return 33;
    fmt.Format=DXGI_FORMAT_BC7_TYPELESS;
    if(!SUPPORT(bc7 & D3D12_FORMAT_SUPPORT1_TEXTURE2D, sampled | drawn | depth | stored | msaa) || fmt.Support2 ||
       !fmt.Support1 != !bc7) return 34;
    D3D12_FEATURE_DATA_FORMAT_INFO info={.Format=DXGI_FORMAT_R8G8B8A8_UNORM};
    if(CHECK(dev,FORMAT_INFO,info)!=S_OK||info.PlaneCount!=1)return 18;
    D3D12_FEATURE_DATA_MULTISAMPLE_QUALITY_LEVELS sample={.Format=DXGI_FORMAT_R8G8B8A8_UNORM,.SampleCount=1};
    if(CHECK(dev,MULTISAMPLE_QUALITY_LEVELS,sample)!=S_OK||sample.NumQualityLevels!=1)return 19;
    sample.Format=DXGI_FORMAT_B8G8R8A8_TYPELESS;
    sample.NumQualityLevels=0;
    if(CHECK(dev,MULTISAMPLE_QUALITY_LEVELS,sample)!=S_OK||sample.NumQualityLevels!=1)return 24;
    sample.SampleCount=4;
    if(CHECK(dev,MULTISAMPLE_QUALITY_LEVELS,sample)!=S_OK||sample.NumQualityLevels!=quality.NumQualityLevels)return 20;
    sample.SampleCount=2;
    sample.NumQualityLevels=UINT_MAX;
    if(CHECK(dev,MULTISAMPLE_QUALITY_LEVELS,sample)!=S_OK||sample.NumQualityLevels)return 47;
    D3D12_FEATURE_DATA_D3D12_OPTIONS1 opt={.WaveOps=-1, .Int64ShaderOps=-1};
    if(CHECK(dev,D3D12_OPTIONS1,opt)!=S_OK || (UINT)opt.WaveOps>1 || (UINT)opt.Int64ShaderOps>1)return 21;
    if(opt.WaveOps) {
        if(opt.WaveLaneCountMin<4 || opt.WaveLaneCountMin>opt.WaveLaneCountMax ||
           opt.WaveLaneCountMax>128 || opt.TotalLaneCount<opt.WaveLaneCountMax)return 48;
    } else if(opt.WaveLaneCountMin||opt.WaveLaneCountMax||opt.TotalLaneCount)return 49;
    LUID luid=ID3D12Device_GetAdapterLuid(dev);
    if(luid.LowPart!=1 || luid.HighPart)return 30;
    D3D12_FEATURE_DATA_SHADER_MODEL sm={(D3D_SHADER_MODEL)0x66};
    if(CHECK(dev,SHADER_MODEL,sm)!=S_OK)return 22;
    UINT highest=sm.HighestShaderModel;
#ifdef EXPECT_EXPERIMENT
    if(highest!=0x66)return 28;
#else
    if(opt.WaveOps ? (highest!=0x60 && highest!=0x65 && highest!=0x66) : highest!=0x51)return 28;
    if(highest==0x66 && !opt.Int64ShaderOps)return 51;
#endif
    const UINT models[]={0x51,0x60,0x64,0x65,0x66};
    for(UINT i=0;i<sizeof(models)/sizeof(*models);++i) {
        sm.HighestShaderModel=(D3D_SHADER_MODEL)models[i];
        if(CHECK(dev,SHADER_MODEL,sm)!=S_OK ||
           (UINT)sm.HighestShaderModel!=(models[i]<highest?models[i]:highest))return 50;
    }
    sm.HighestShaderModel=(D3D_SHADER_MODEL)0x67;
    if(CHECK(dev,SHADER_MODEL,sm)!=E_INVALIDARG)return 29;
    if(ID3D12Device_CheckFeatureSupport(dev,D3D12_FEATURE_FORMAT_INFO,&fmt,1)!=E_INVALIDARG)return 23;
    if(ID3D12Device_CheckFeatureSupport(dev,D3D12_FEATURE_FORMAT_INFO,NULL,sizeof(info))!=E_INVALIDARG)return 24;
    D3D12_FEATURE_DATA_D3D12_OPTIONS caps = {0};
    if(CHECK(dev,D3D12_OPTIONS,caps)!=S_OK || caps.ResourceHeapTier!=D3D12_RESOURCE_HEAP_TIER_1 ||
       (caps.ResourceBindingTier!=D3D12_RESOURCE_BINDING_TIER_1 &&
        caps.ResourceBindingTier!=D3D12_RESOURCE_BINDING_TIER_2) || caps.DoublePrecisionFloatShaderOps ||
       caps.MaxGPUVirtualAddressBitsPerResource!=26) return 26;
    if(ID3D12Device_GetDeviceRemovedReason(dev)!=S_OK)return 28;
    if(ID3D12Device_Release(dev))return 25;
    return 42;
}
