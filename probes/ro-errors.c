#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <roapi.h>
#include <stdint.h>
#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
uint64_t entry(void) {
    HMODULE m=LoadLibraryW(L"api-ms-win-core-winrt-error-l1-1-0.dll");
    HRESULT (WINAPI *get)(void **)= (void *)GetProcAddress(m,"GetRestrictedErrorInfo");
    BOOL (WINAPI *originate)(HRESULT,UINT,PCWSTR)= (void *)GetProcAddress(m,"RoOriginateErrorW");
    HMODULE base=LoadLibraryW(L"combase.dll");
    HRESULT (WINAPI *reg)(void *,UINT64 *,void **)= (void *)GetProcAddress(base,"RoRegisterForApartmentShutdown");
    HRESULT (WINAPI *unreg)(void *)=(void *)GetProcAddress(base,"RoUnregisterForApartmentShutdown");
    CHECK(m && get && originate && reg && unreg);
    void *p=(void *)1, *cookie=NULL;
    CHECK(get(&p)==E_NOTIMPL && !p && !originate(E_FAIL,1,L"!"));
    UINT64 id=0,again=0;
    CHECK(reg(NULL,&id,&cookie)==CO_E_NOTINITIALIZED);
    CHECK(RoInitialize(RO_INIT_MULTITHREADED)==S_OK);
    CHECK(reg(NULL,&id,&cookie)==S_OK && cookie && id);
    CHECK(RoGetApartmentIdentifier(&again)==S_OK && id==again);
    CHECK(unreg(cookie)==S_OK && unreg(cookie)==E_INVALIDARG);
    RoUninitialize();
    return 0x524f4552;
}
