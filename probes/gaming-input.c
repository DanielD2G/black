#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <roapi.h>
#include <winstring.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
typedef struct Obj { void *(**vt)(void); } Obj;
typedef HRESULT (WINAPI *Method)(Obj *,uintptr_t,uintptr_t,uintptr_t);
#define CALL(o,n,b,c,d) ((Method)(uintptr_t)((o)->vt[n]))(o,(uintptr_t)(b),(uintptr_t)(c),(uintptr_t)(d))
static const GUID ids[] = {
    {0x8bbce529,0xd49c,0x39e9,{0x95,0x60,0xe4,0x7d,0xde,0x96,0xb7,0xc8}},
    {0xeb8d0792,0xe95a,0x4b19,{0xaf,0xc7,0x0a,0x59,0xf8,0xbf,0x75,0x9e}}
};
static const WCHAR names[][48]={L"Windows.Gaming.Input.Gamepad", L"Windows.Gaming.Input.RawGameController"};
static volatile ULONG refs = 1;
static ULONG WINAPI retain(void) {return ++refs;}
static ULONG WINAPI release(void) {return --refs;}
static HRESULT WINAPI invoke(void) {return S_OK;}
static const uintptr_t methods[] = {0,(uintptr_t)retain,(uintptr_t)release,(uintptr_t)invoke};
static const uintptr_t *handler=methods;
uint64_t entry(void) {
    HMODULE game=LoadLibraryA("gameinput.dll");
    typedef HRESULT (WINAPI *GameCreate)(void **);
    GameCreate create=(GameCreate)(uintptr_t)GetProcAddress(game,"GameInputCreate");
    void *obj=(void *)1;
    CHECK(game && create && create(&obj)==E_NOTIMPL && !obj);
    HMODULE dll=LoadLibraryA("windows.gaming.input.dll");
    typedef HRESULT (WINAPI *GetFactory)(HSTRING,Obj **);
    GetFactory get=(GetFactory)(uintptr_t)GetProcAddress(dll,"DllGetActivationFactory");
    CHECK(dll && get && RoInitialize(RO_INIT_MULTITHREADED)==S_OK);
    for(unsigned i=0;i<2;i++) {
        HSTRING h;
        unsigned len=0;
        while(names[i][len]) len++;
        CHECK(!WindowsCreateString(names[i],len,&h));
        Obj *factory=NULL,*stat=NULL,*view=NULL,*pad=(Obj *)1;
        CHECK(!get(h,&factory) && factory);
        CHECK(CALL(factory,0,&ids[1-i],&stat,0)==E_NOINTERFACE && !stat);
        CHECK(!CALL(factory,0,&ids[i],&stat,0) && stat);
        CHECK(!CALL(stat,2,0,0,0));
        CHECK(!RoGetActivationFactory(h,&ids[i],(void **)&stat) && stat);
        UINT64 token=0;
        CHECK(!CALL(stat,6,&handler,&token,0) && token && refs==2);
        CHECK(!CALL(stat,7,token,0,0) && refs==1);
        CHECK(!CALL(stat,10,&view,0,0) && view);
        UINT32 count=99;
        CHECK(!CALL(view,7,&count,0,0) && count<=4);
        CHECK(CALL(view,6,count,&pad,0)==E_BOUNDS && !pad);
        if(count) {
            CHECK(!CALL(view,6,0,&pad,0) && pad);
            UINT64 reading[8]={0};
            CHECK(!CALL(pad,i ? 6 : 8,reading,0,0));
            if(i) CHECK(reading[0]==6);
            CALL(pad,2,0,0,0);
        }
        CHECK(!CALL(view,2,0,0,0) && !CALL(stat,2,0,0,0) && !CALL(factory,2,0,0,0));
        CHECK(!WindowsDeleteString(h));
    }
    RoUninitialize();
    return 0x57474931;
}
