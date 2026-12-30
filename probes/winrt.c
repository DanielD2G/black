#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <winstring.h>
#include <roapi.h>
#include <stdint.h>

#ifndef ITERATIONS
#define ITERATIONS 512
#endif

static const GUID iid = {0x00000035,0,0,{0xc0,0,0,0,0,0,0,0x46}};
static const WCHAR class_name[] = L"Windows.Gaming.Input.Missing";

uint64_t entry(void) {
    HMODULE runtime = LoadLibraryW(L"api-ms-win-appmodel-runtime-l1-1-2.dll");
    union {
        FARPROC fn;
        LONG (WINAPI *query)(HANDLE, DWORD *);
    } policy = {.fn=GetProcAddress(runtime, "AppPolicyGetThreadInitializationType")};
    DWORD value = ~0u;
    if (!runtime || !policy.fn || policy.query(GetCurrentProcessToken(), &value) != ERROR_SUCCESS || value != 0) return 61;
    HANDLE token;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token)) return 62;
    value = ~0u;
    if (policy.query(token, &value) != ERROR_SUCCESS || value != 0 || !CloseHandle(token)) return 63;
    value = ~0u;
    if (policy.query(token, &value) != ERROR_INVALID_HANDLE || value != ~0u) return 64;
    HMODULE module=LoadLibraryW(L"api-ms-win-core-winrt-string-l1-1-0.dll");
    if (!module) return 1;
    union {
        FARPROC fn;
        HRESULT (WINAPI *create)(PCWSTR,UINT32,HSTRING_HEADER *,HSTRING *);
    } dynamic = {.fn=GetProcAddress(module,"WindowsCreateStringReference")};
    if (!dynamic.fn) return 2;
    HSTRING_HEADER header;
    HSTRING ref=NULL,copy=NULL,dup=NULL,slice=NULL,cat=NULL;
    UINT32 n=99;
    INT32 order=99;
    BOOL embedded=FALSE;
    if (WindowsCreateString(NULL,0,&copy)||copy||!WindowsIsStringEmpty(NULL)) return 3;
    PCWSTR raw=WindowsGetStringRawBuffer(NULL,&n);
    if (!raw||*raw||n) return 4;
    if (WindowsCreateString(NULL,1,&copy)!=E_POINTER || copy) return 5;
    if (dynamic.create(class_name,1,&header,&ref)!=E_INVALIDARG||ref) return 6;
    if (dynamic.create(class_name,ARRAYSIZE(class_name)-1,&header,&ref)) return 7;
    if (WindowsGetStringRawBuffer(ref,&n)!=class_name || n!=ARRAYSIZE(class_name)-1) return 8;
    void *factory=(void *)1;
    if (RoGetActivationFactory(ref,&iid,&factory)!=CO_E_NOTINITIALIZED || factory) return 9;
    if (RoInitialize(RO_INIT_MULTITHREADED)!=S_OK || RoInitialize(RO_INIT_MULTITHREADED)!=S_FALSE) return 10;
    if (RoInitialize(RO_INIT_SINGLETHREADED)!=RPC_E_CHANGED_MODE) return 11;
    HMODULE buffer = LoadLibraryW(L"api-ms-win-core-winrt-robuffer-l1-1-0.dll");
    if (!buffer) return 65;
    union {
        FARPROC fn;
        HRESULT (WINAPI *get)(IMarshal **);
    } marshaler = {.fn=GetProcAddress(buffer, "RoGetBufferMarshaler")};
    IMarshal *object = NULL;
    if (!marshaler.fn || marshaler.get(&object) != S_OK || !object) return 66;
    static const GUID marshal_id = {3,0,0,{0xc0,0,0,0,0,0,0,0x46}};
    IMarshal *again = NULL;
    if (object->lpVtbl->QueryInterface(object, &marshal_id, (void **)&again) || !again) return 67;
    again->lpVtbl->Release(again);
    object->lpVtbl->Release(object);
    FreeLibrary(buffer);
    UINT64 apt=0;
    if (RoGetApartmentIdentifier(&apt)||!apt) return 12;
    if (RoGetActivationFactory(ref,&iid,&factory)!=REGDB_E_CLASSNOTREG || factory) return 13;
    IInspectable *instance=(IInspectable *)1;
    if (RoActivateInstance(ref,&instance)!=REGDB_E_CLASSNOTREG || instance) return 14;
    RoUninitialize();RoUninitialize();
    CO_MTA_USAGE_COOKIE first=NULL, second=NULL;
    APTTYPE type;
    APTTYPEQUALIFIER qualifier;
    if (CoIncrementMTAUsage(&first) || !first || CoIncrementMTAUsage(&second) || !second || first==second)
        return 32;
    if (CoGetApartmentType(&type, &qualifier) || type!=APTTYPE_MTA || qualifier!=APTTYPEQUALIFIER_IMPLICIT_MTA)
        return 33;
    if (CoDecrementMTAUsage(first) || CoDecrementMTAUsage(first)!=E_INVALIDARG ||
        CoGetApartmentType(&type,&qualifier) || CoDecrementMTAUsage(second) ||
        CoGetApartmentType(&type,&qualifier)!=CO_E_NOTINITIALIZED)
        return 34;
    if (WindowsDeleteString(ref)) return 15;
    WCHAR text[]={L'X',0,0xd800,0x100,0};
    HSTRING_HEADER h;
    if (WindowsCreateStringReference(text,4,&h,&ref))return 16;
    if (WindowsDuplicateString(ref,&copy)||copy==ref) return 17;
    text[0]=L'Y';
    if (WindowsDuplicateString(copy,&dup)||WindowsDeleteString(copy)) return 18;
    if (WindowsGetStringLen(dup)!=4||WindowsIsStringEmpty(dup))return 19;
    if (WindowsStringHasEmbeddedNull(dup,&embedded)||!embedded)return 20;
    if (WindowsCompareStringOrdinal(dup,ref,&order)||order!=-1) return 21;
    raw=WindowsGetStringRawBuffer(dup,&n);
    if (!raw || n!=4 || raw[0]!=L'X'||raw[2]!=0xd800||raw[4]) return 22;
    if (WindowsSubstringWithSpecifiedLength(dup,2,2,&slice)||WindowsGetStringLen(slice)!=2) return 23;
    if (WindowsConcatString(dup,slice,&cat)||WindowsGetStringLen(cat)!=6) return 24;
    if (WindowsDeleteString(dup)||WindowsDeleteString(cat)||WindowsDeleteString(slice)) return 25;
    HSTRING_BUFFER buf;
    WCHAR *data;
    if (WindowsPreallocateStringBuffer(2,&data,&buf)||!buf||!data||data[2])return 26;
    data[0]=0x100;data[1]=0;
    if (WindowsPromoteStringBuffer(buf,&copy)||!copy||WindowsGetStringRawBuffer(copy,NULL)!=data)return 27;
    if (WindowsSubstring(copy,3,&slice)!=E_BOUNDS||slice)return 28;
    if (WindowsDeleteString(copy))return 29;
    if (WindowsPreallocateStringBuffer(5,&data,&buf)||!buf||WindowsDeleteStringBuffer(buf))return 30;
    for (unsigned i=0;i<ITERATIONS;i++) {
        if (dynamic.create(class_name,ARRAYSIZE(class_name)-1,&header,&ref)||
            WindowsDuplicateString(ref,&copy)||WindowsCompareStringOrdinal(copy,ref,&order)||order||
            WindowsDeleteString(copy)) return 31;
    }
    return 42;
}
