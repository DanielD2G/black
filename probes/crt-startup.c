#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#include <stdio.h>
#include <direct.h>
#include <errno.h>
#include <malloc.h>
#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)
__declspec(dllimport) char *_Getdays(void);
__declspec(dllimport) wchar_t *_W_Getmonths(void);
__declspec(dllimport) void *_Gettnames(void);
__declspec(dllimport) int _dsign(double);
__declspec(dllimport) int _fdsign(float);
__declspec(dllimport) int _timespec64_get(void *, int);
__declspec(dllimport) int _timespec32_get(void *, int);
__declspec(dllimport) double lgamma(double);
__declspec(dllimport) double expm1(double);
__declspec(dllimport) double log1p(double);
static int format(char *dst, size_t size, size_t count, const char *fmt, ...) {
    va_list args;
    va_start(args,fmt);
    int n=__stdio_common_vsnprintf_s(0,dst,size,count,fmt,NULL,args);
    va_end(args);
    return n;
}
uint64_t entry(void) {
    wchar_t buf[64];
    CHECK(_itow_s(-123,buf,5,10)==0 && buf[0]=='-' && buf[3]=='3' && !buf[4]);
    CHECK(_itow_s(-1,buf,3,16)==ERANGE && !buf[0]);
    CHECK(_itow_s(-1,buf,64,16)==0 && wcsnlen(buf,64)==8 && buf[7]=='f');
    CHECK(_wgetcwd(buf,64)==buf && buf[1]==':' && !_wchdir(buf));
    CHECK(!_wgetcwd(buf,1) && errno==ERANGE);
    void *p=_aligned_offset_malloc(69,64,7);
    CHECK(p && !(((uintptr_t)p+7)&63));
    ((char *)p)[68]=9;
    _aligned_free(p);
    CHECK(!_aligned_offset_malloc(8,16,8) && errno==EINVAL);
    CHECK(_dsign(-0.0)==0x8000 && !_fdsign(0.0f));
    CHECK(lgamma(1.0)==0 && expm1(0.0)==0 && log1p(0.0)==0);
    char *days=_Getdays();
    wchar_t *months=_W_Getmonths();
    void **names=_Gettnames();
    CHECK(days && days[0]==':' && days[1]=='S' && days[4]==':');
    CHECK(months && months[1]=='J' && names && *(char *)names[0]=='S' && *(wchar_t *)names[44]=='S');
    free(names); free(months); free(days);
    struct { int64_t sec; int ns; } ts;
    int sec32[2];
    CHECK(!_timespec64_get(&ts,2) && _timespec64_get(&ts,1)==1);
    CHECK(ts.sec>0 && (unsigned)ts.ns<1000000000 && ts.ns%100==0);
    CHECK(_timespec32_get(sec32,1) && sec32[0]>=ts.sec);
    char str[5];
    CHECK(format(str,5,4,"%d",123)==3 && str[2]=='3' && str[3]==0);
    CHECK(format(str,5,(size_t)-1,"%s","abcdef")==-1 && str[3]=='d' && !str[4]);
    FILE *file=fopen("wide.tmp","w+b");
    CHECK(file && setvbuf(file,NULL,_IONBF,0)==0);
    _lock_file(file);
    CHECK(fputwc(0x2603,file)==0x2603);
    _unlock_file(file);
    rewind(file);
    CHECK(fgetwc(file)==0x2603 && ungetwc(0x1234,file)==0x1234 && fgetwc(file)==0x1234);
    CHECK(fgetwc(file)==WEOF && !fclose(file));
    return 0x43525453;
}
