#define COBJMACROS
#define INITGUID
#include <windows.h>
#include <mmdeviceapi.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
typedef HRESULT (WINAPI *Factory)(REFCLSID,REFIID,void **);
static const GUID xa_class={0x5a508685,0xa254,0x4fba,{0x9b,0x82,0x9a,0x24,0xb0,0x03,0x06,0xaf}};
static const GUID xa_iid={0x8bcf1f58,0x9fe7,0x4583,{0x8a,0xc6,0xe2,0xad,0xc4,0x65,0xc8,0xbb}};
typedef HRESULT (WINAPI *Count)(void *,UINT *);
typedef HRESULT (WINAPI *Details)(void *,UINT,void *);
typedef HRESULT (WINAPI *Initialize)(void *,UINT,UINT);
static BYTE details[1068];
uint64_t entry(void) {
    HMODULE dll=LoadLibraryW(L"mmdevapi.dll");
    Factory get=(Factory)(uintptr_t)GetProcAddress(dll,"DllGetClassObject");
    CHECK(dll && get);
    IClassFactory *factory=NULL;
    IMMDeviceEnumerator *e=NULL;
    CHECK(get(&CLSID_MMDeviceEnumerator,&IID_IMMDeviceEnumerator,(void **)&factory)==E_NOINTERFACE && !factory);
    CHECK(!get(&CLSID_MMDeviceEnumerator,&IID_IClassFactory,(void **)&factory) && factory);
    CHECK(IClassFactory_CreateInstance(factory,(IUnknown *)factory,&IID_IMMDeviceEnumerator,(void **)&e)==CLASS_E_NOAGGREGATION && !e);
    CHECK(!IClassFactory_CreateInstance(factory,NULL,&IID_IMMDeviceEnumerator,(void **)&e) && e);
    IMMDeviceCollection *list=NULL;
    CHECK(IMMDeviceEnumerator_EnumAudioEndpoints(e,(EDataFlow)3,DEVICE_STATE_ACTIVE,&list)==E_INVALIDARG);
    CHECK(!IMMDeviceEnumerator_EnumAudioEndpoints(e,eRender,DEVICE_STATE_ACTIVE,&list) && list);
    UINT n=42;
    CHECK(!IMMDeviceCollection_GetCount(list,&n) && n<=1);
    IMMDevice *dev=NULL;
    CHECK(IMMDeviceCollection_Item(list,n,&dev)==E_INVALIDARG && !dev);
    CHECK(!IMMDeviceCollection_Release(list) && !IMMDeviceEnumerator_Release(e) && !IClassFactory_Release(factory));
    dll=LoadLibraryW(L"XAudio2_7.DLL");
    get=(Factory)(uintptr_t)GetProcAddress(dll,"DllGetClassObject");
    CHECK(dll && get && !GetProcAddress(dll,"XAudio2Create"));
    CHECK(get(&CLSID_MMDeviceEnumerator,&IID_IClassFactory,(void **)&factory)==CLASS_E_CLASSNOTAVAILABLE && !factory);
    CHECK(!get(&xa_class,&IID_IClassFactory,(void **)&factory) && factory);
    IUnknown *engine=NULL;
    CHECK(IClassFactory_CreateInstance(factory,NULL,&IID_IMMDeviceEnumerator,(void **)&engine)==E_NOINTERFACE && !engine);
    CHECK(!IClassFactory_CreateInstance(factory,NULL,&xa_iid,(void **)&engine) && engine);
    void **vtable=*(void ***)engine;
    CHECK(!((Initialize)vtable[5])(engine,0,0xffffffff));
    CHECK(((Initialize)vtable[5])(engine,0,0xffffffff)==(HRESULT)0x88960001);
    UINT count=99;
    CHECK(!((Count)vtable[3])(engine,&count) && count==n);
    CHECK(((Details)vtable[4])(engine,count,details)==(HRESULT)0x88960001);
    if(count) CHECK(!((Details)vtable[4])(engine,0,details) && details[0] && details[512] && details[1024]==15 && details[1028]==0xfe);
    CHECK(!IUnknown_Release(engine) && !IClassFactory_Release(factory));
    CHECK(!CoInitializeEx(NULL,COINIT_MULTITHREADED));
    CHECK(!CoCreateInstance(&xa_class,NULL,CLSCTX_INPROC_SERVER,&xa_iid,(void **)&engine) && engine);
    CHECK(!IUnknown_Release(engine));
    CoUninitialize();
    return 0x4d4d4431;
}
