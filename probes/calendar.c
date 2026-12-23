#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
#define LOAD(ret, name, args) ret (*name) args = (void *)GetProcAddress(m,#name); CHECK(name)
uint64_t entry(void) {
    HMODULE m=LoadLibraryW(L"icu.dll");
    CHECK(m);
    LOAD(void *,ucal_open,(const WCHAR*,int,const char*,int,int*));
    LOAD(void,ucal_close,(void*));
    LOAD(int,ucal_get,(void*,int,int*));
    LOAD(void,ucal_setMillis,(void*,double,int*));
    LOAD(int,ucal_getDefaultTimeZone,(WCHAR*,int,int*));
    LOAD(int,ucal_getCanonicalTimeZoneID,(const WCHAR*,int,WCHAR*,int,BYTE*,int*));
    LOAD(void *,ucal_openTimeZoneIDEnumeration,(int,const char*,const int*,int*));
    LOAD(int,uenum_count,(void*,int*));
    LOAD(const WCHAR *,uenum_unext,(void*,int*,int*));
    LOAD(void,uenum_close,(void*));
    int status=0;
    int size=ucal_getDefaultTimeZone(NULL,0,&status);
    CHECK(size>0 && status==15);
    status=0;
    WCHAR buf[128];
    BYTE system=0;
    CHECK(ucal_getCanonicalTimeZoneID(L"UTC",-1,buf,128,&system,&status)==7 && system && buf[7]==0);
    void *cal=ucal_open(L"Etc/UTC",-1,NULL,1,&status);
    CHECK(cal && !status);
    ucal_setMillis(cal,0.0,&status);
    CHECK(!status && ucal_get(cal,1,&status)==1970 && ucal_get(cal,5,&status)==1 && ucal_get(cal,15,&status)==0);
    ucal_close(cal);
    void *ids=ucal_openTimeZoneIDEnumeration(0,NULL,NULL,&status);
    CHECK(ids && uenum_count(ids,&status)>0);
    int total=uenum_count(ids,&status);
    int len=0;
    const WCHAR *zone=uenum_unext(ids,&len,&status);
    CHECK(zone && len>0 && !zone[len]);
    CHECK(uenum_count(ids,&status)==total);
    uenum_close(ids);
    return 0x5543414c;
}
