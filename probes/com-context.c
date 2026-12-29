#define WIN32_LEAN_AND_MEAN
#define COBJMACROS
#include <windows.h>
#include <objbase.h>
#include <ctxtcall.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static const IID unknown = {0, 0, 0, {0xc0,0,0,0,0,0,0,0x46}};
static const IID threading = {0x1ce, 0, 0, {0xc0,0,0,0,0,0,0,0x46}};
static const IID callback = {0x1da, 0, 0, {0xc0,0,0,0,0,0,0,0x46}};
static IContextCallback *context;
static HRESULT WINAPI mark(ComCallData *p) {
    p->dwReserved = 42;
    return S_FALSE;
}
static unsigned released;
static ULONG WINAPI release(IUnknown *self) {
    (void)self;
    return ++released;
}
static IUnknownVtbl methods = {.Release = release};
static IUnknown owner = {&methods};
static IUnknown *object;
static ULONG_PTR token;
static DWORD WINAPI worker(void *arg) {
    ULONG_PTR local;
    CHECK(CoInitializeEx(NULL, COINIT_MULTITHREADED) == S_OK);
    CHECK(CoGetContextToken(&local) == S_OK && local != token);
    ComCallData data = {0};
    CHECK(IContextCallback_ContextCallback(context, mark, &data, &unknown, 0, NULL) == RPC_E_WRONG_THREAD);
    CHECK(!data.dwReserved);
    IUnknown *copy = NULL;
    CHECK(CoGetInterfaceAndReleaseStream(arg, &unknown, (void **)&copy) == S_OK);
    CHECK(copy == object && IUnknown_Release(copy) == 1);
    CoUninitialize();
    return 0;
}

DWORD entry(void) {
    CHECK(CoGetContextToken(&token) == CO_E_NOTINITIALIZED);
    CHECK(CoInitialize(NULL) == S_OK && CoInitializeEx(NULL, COINIT_MULTITHREADED) == RPC_E_CHANGED_MODE);
    CHECK(CoInitializeSecurity(NULL, -1, NULL, NULL, 0, 3, NULL, 0, NULL) == S_OK);
    CHECK(CoInitializeSecurity(NULL, -1, NULL, NULL, 0, 3, NULL, 0, NULL) == RPC_E_TOO_LATE);
    STGMEDIUM medium = {0};
    medium.tymed = TYMED_HGLOBAL;
    HGLOBAL memory = medium.hGlobal = GlobalAlloc(GMEM_MOVEABLE, 8);
    CHECK(memory && GlobalSize(memory) >= 8);
    medium.pUnkForRelease = &owner;
    ReleaseStgMedium(&medium);
    CHECK(released == 1 && GlobalSize(memory) >= 8);
    medium.tymed = TYMED_HGLOBAL;
    medium.hGlobal = memory;
    medium.pUnkForRelease = NULL;
    ReleaseStgMedium(&medium);
    CHECK(!GlobalSize(memory) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(CoGetContextToken(&token) == S_OK && token);
    IComThreadingInfo *info;
    APTTYPE apt;
    CHECK(CoGetObjectContext(&threading, (void **)&info) == S_OK);
    CHECK(IComThreadingInfo_GetCurrentApartmentType(info, &apt) == S_OK && apt == APTTYPE_MAINSTA);
    IComThreadingInfo_Release(info);
    CHECK(CoGetObjectContext(&callback, (void **)&context) == S_OK);
    ComCallData data = {0};
    CHECK(IContextCallback_ContextCallback(context, mark, &data, &unknown, 0, NULL) == S_FALSE);
    CHECK(data.dwReserved == 42);
    CHECK(CoAddRefServerProcess() == 1 && CoReleaseServerProcess() == 0);
    CHECK(CoCreateFreeThreadedMarshaler(NULL, &object) == S_OK && object);
    CHECK(CoSetProxyBlanket(object,0,0,NULL,0,0,NULL,0) == E_NOINTERFACE);
    IStream *stream;
    CHECK(CoMarshalInterThreadInterfaceInStream(&unknown, object, &stream) == S_OK);
    HANDLE t = CreateThread(NULL, 0, worker, stream, 0, NULL);
    DWORD code = 999;
    CHECK(t && WaitForSingleObject(t, 5000) == WAIT_OBJECT_0 && GetExitCodeThread(t, &code));
    if (code) return 0x100 + code;
    CloseHandle(t);
    CHECK(IUnknown_Release(object) == 0);
    CoUninitialize();
    CHECK(CoGetContextToken(&token) == CO_E_NOTINITIALIZED);
    CHECK(CoInitialize(NULL) == S_OK);
    CHECK(IContextCallback_ContextCallback(context, mark, &data, &unknown, 0, NULL) == RPC_E_WRONG_THREAD);
    IContextCallback_Release(context);
    CoUninitialize();
    return 0x434f4d31;
}
