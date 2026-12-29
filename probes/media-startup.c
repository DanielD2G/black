#define COBJMACROS
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <stdint.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <mferror.h>
#include <wmsdkidl.h>
#define CHECK(x) do {if (!(x)) return __LINE__;} while (0)

static volatile LONG refs=1, invoked;
static ULONG WINAPI retain(IMFAsyncCallback *cb) {(void)cb; return ++refs;}
static ULONG WINAPI release(IMFAsyncCallback *cb) {(void)cb; return --refs;}
static HRESULT WINAPI invoke(IMFAsyncCallback *cb,IMFAsyncResult *res) {
    if(cb && IMFAsyncResult_GetStatus(res)==E_ABORT) invoked++;
    return S_OK;
}
static IMFAsyncCallbackVtbl methods = {.AddRef=retain,.Release=release,.Invoke=invoke};
static IMFAsyncCallback callback={&methods};
static const GUID zero;
static const GUID alloc_id={0x545b3a48,0x3283,0x4f62,{0x86,0x6f,0xa6,0x2d,0x8f,0x59,0x8f,0x9f}};
uint64_t entry(void) {
    CHECK(!MFStartup(MF_VERSION,MFSTARTUP_LITE));
    UINT32 n,d;
    CHECK(!MFAverageTimePerFrameToFrameRate(333667,&n,&d) && n==30000 && d==1001);
    CHECK(!MFAverageTimePerFrameToFrameRate(125000,&n,&d) && n==80 && d==1);
    CHECK(!MFAverageTimePerFrameToFrameRate(0,&n,&d) && !n && !d);
    IMFActivate **items=(void *)1;
    CHECK(!MFTEnumEx(zero,0,NULL,NULL,&items,&n) && !n && !items);
    IMFAsyncResult *result=NULL;
    IMFMediaType *type=NULL;
    CHECK(!MFCreateMediaType(&type));
    CHECK(!MFCreateAsyncResult((IUnknown *)type,&callback,NULL,&result) && result && refs==2);
    IUnknown *obj=NULL;
    CHECK(IMFAsyncResult_GetState(result,&obj)==E_POINTER && !obj);
    CHECK(!IMFAsyncResult_GetObject(result,&obj) && obj==(IUnknown *)type);
    IUnknown_Release(obj);
    CHECK(!IMFAsyncResult_SetStatus(result,E_ABORT) && IMFAsyncResult_GetStatus(result)==E_ABORT);
    CHECK(!MFInvokeCallback(result) && invoked==1);
    CHECK(!IMFAsyncResult_Release(result) && refs==1);
    void *service=(void *)1;
    CHECK(MFGetService((IUnknown *)type,&zero,&zero,&service)==E_NOINTERFACE && !service);
    IMFDXGIDeviceManager *manager=NULL;
    CHECK(MFCreateDXGIDeviceManager(NULL,&manager)==E_POINTER && !manager);
    CHECK(!MFCreateDXGIDeviceManager(&n,&manager) && manager && n);
    HANDLE handle=(HANDLE)1;
    CHECK(IMFDXGIDeviceManager_OpenDeviceHandle(manager,&handle)==(HRESULT)0x80041000 && !handle);
    CHECK(IMFDXGIDeviceManager_ResetDevice(manager,NULL,n)==E_INVALIDARG);
    CHECK(!IMFDXGIDeviceManager_Release(manager));
    IMFVideoSampleAllocatorEx *alloc=NULL;
    CHECK(MFCreateVideoSampleAllocatorEx(&zero,(void **)&alloc)==E_NOINTERFACE && !alloc);
    CHECK(!MFCreateVideoSampleAllocatorEx(&alloc_id,(void **)&alloc) && alloc);
    IMFSample *sample=NULL;
    CHECK(IMFVideoSampleAllocatorEx_AllocateSample(alloc,&sample)==MF_E_NOT_INITIALIZED && !sample);
    CHECK(!IMFMediaType_SetGUID(type,&MF_MT_MAJOR_TYPE,&MFMediaType_Video));
    CHECK(!IMFMediaType_SetGUID(type,&MF_MT_SUBTYPE,&MFVideoFormat_RGB32));
    CHECK(!IMFMediaType_SetUINT64(type,&MF_MT_FRAME_SIZE,(UINT64_C(8)<<32)|4));
    CHECK(!IMFVideoSampleAllocatorEx_InitializeSampleAllocator(alloc,1,type));
    CHECK(!IMFVideoSampleAllocatorEx_AllocateSample(alloc,&sample) && sample);
    IMFMediaBuffer *buf=NULL;
    DWORD cap;
    CHECK(!IMFSample_GetBufferByIndex(sample,0,&buf) && !IMFMediaBuffer_GetMaxLength(buf,&cap) && cap==128);
    IMFMediaBuffer_Release(buf); IMFSample_Release(sample);
    CHECK(!IMFVideoSampleAllocatorEx_Release(alloc) && !IMFMediaType_Release(type));
    IMFSinkWriter *sink=(void *)1;
    CHECK(MFCreateSinkWriterFromURL(NULL,NULL,NULL,&sink)==E_INVALIDARG && !sink);
    CHECK(!MFShutdown());
    HMODULE dll=LoadLibraryA("wmvcore.dll");
    __typeof__(&WMCreateSyncReader) create=(__typeof__(&WMCreateSyncReader))(uintptr_t)GetProcAddress(dll,"WMCreateSyncReader");
    IWMSyncReader *reader=NULL;
    CHECK(dll && create && create(NULL,0,NULL)==E_POINTER);
    CHECK(!create(NULL,0,&reader) && reader);
    CHECK(!IWMSyncReader_GetOutputCount(reader,&cap) && !cap);
    CHECK(IWMSyncReader_Close(reader)==(HRESULT)0xc00d002b);
    CHECK(!IWMSyncReader_Release(reader));
    return 0x4d465331;
}
