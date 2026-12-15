#include <stdint.h>

#define CRT __declspec(dllimport)
typedef void (*invalid_fn)(const void *, const void *, const void *, unsigned, uintptr_t);
typedef int (*new_fn)(uintptr_t);
typedef void (*hook)(void);
typedef void (*sig_fn)(int);
struct exception { int kind; char *name; double first, second, result; };
CRT int *__sys_nerr(void);
CRT int *_errno(void);
CRT short _dclass(double);
CRT short _fdclass(float);
CRT short _ldclass(double);
CRT double sqrt(double);
CRT float sqrtf(float);
CRT double ldexp(double, int);
CRT double log(double);
CRT void __setusermatherr(int (*)(struct exception *));
CRT new_fn _set_new_handler(new_fn);
CRT new_fn _query_new_handler(void);
CRT int _callnewh(uintptr_t);
CRT invalid_fn _set_invalid_parameter_handler(invalid_fn);
CRT invalid_fn _get_invalid_parameter_handler(void);
CRT invalid_fn _set_thread_local_invalid_parameter_handler(invalid_fn);
CRT invalid_fn _get_thread_local_invalid_parameter_handler(void);
CRT void _invalid_parameter_noinfo(void);
CRT void _invalid_parameter_noinfo_noreturn(void);
CRT void _exit(int);
CRT void abort(void);
CRT void terminate(void);
CRT hook set_terminate(hook);
CRT hook _get_terminate(void);
CRT sig_fn signal(int, sig_fn);
CRT int _crt_atexit(hook);

static volatile unsigned hits;
static inline int retry(uintptr_t size) { return size == UINT64_C(0x123456789) ? -3 : 0; }
static inline void global(const void *a,const void *b,const void *c,unsigned d,uintptr_t e) {
    if (a || b || c || d || e) _exit(21);
    hits += 1;
}
static inline void local(const void *a,const void *b,const void *c,unsigned d,uintptr_t e) {
    if (a || b || c || d || e) _exit(22);
    hits += 16;
}
static inline int math_error(struct exception *e) {
    if (e->kind == 1 && e->first == -4.0 && e->second == 0 &&
        e->name[0]=='s' && e->name[1]=='q' && e->name[2]=='r' && e->name[3]=='t' && !e->name[4]) {
        hits += 256;
        e->result=12.5;
        return 1;
    }
    if (e->kind == 2 && e->first == 0 && e->name[0]=='l') {
        e->result=-2;
        hits += 4096;
        return 0;
    }
    if (e->kind == 1 && e->first == -9.0 && e->name[4] == 'f' && !e->name[5]) {
        e->result = 8.5;
        hits += 65536;
        return 1;
    }
    if (e->kind == 3 && e->first == 1 && e->second == 1024 && e->name[0] == 'l' && e->name[1] == 'd') {
        e->result = 14;
        hits += 1048576;
        return 1;
    }
    _exit(23);
    return 0;
}
static inline void failed(void) { _exit(24); }
static inline void term(void) { hits=0x1234; }
static inline void caught(int s) {
    if(s!=22 || hits!=0x1234 || signal(22,0)!=0) _exit(25);
    _exit((int)0xc7215002u);
}

uint64_t entry(void) {
#ifdef BAD_HANDLER
    _set_new_handler((new_fn)(uintptr_t)123);
    _callnewh(40);
#elif defined(NO_HANDLER)
    _invalid_parameter_noinfo();
#elif defined(ABORT_CASE)
    if (_crt_atexit(failed)) return 5;
    abort();
#elif defined(TERMINATE_CASE)
    if (_crt_atexit(failed) || set_terminate(term) || _get_terminate()!=term || signal(22,caught)) return 6;
    terminate();
#elif defined(NORETURN_CASE)
    if (_crt_atexit(failed) || _set_invalid_parameter_handler(global)) return 7;
    _invalid_parameter_noinfo_noreturn();
#elif defined(IGNORED_CASE)
    if (signal(22,(sig_fn)(uintptr_t)1)) return 8;
    abort();
#else
    union {uint64_t u; double d;} x = {1};
    union {uint32_t u; float f;} y = {1};
    if (_dclass(x.d)!=-2 || _fdclass(y.f)!=-2 || _ldclass(-3)!=-1 || _dclass(-0.)!=0) return 1;
    x.u=UINT64_C(0xfff0000000000000); y.u=0x7fc00055;
    if (_dclass(x.d)!=1 || _fdclass(y.f)!=2) return 2;
    int *n=__sys_nerr();
    if (!n || *n!=43 || n!=__sys_nerr()) return 3;
    if (_callnewh(41) || _set_new_handler(retry) || _query_new_handler()!=retry ||
        _callnewh(UINT64_C(0x123456789))!=1 || _callnewh(1) || _set_new_handler(0)!=retry) return 4;
    if (_set_invalid_parameter_handler(global) || _get_invalid_parameter_handler()!=global ||
        _set_thread_local_invalid_parameter_handler(local) || _get_thread_local_invalid_parameter_handler()!=local) return 5;
    _invalid_parameter_noinfo();
    if (hits!=16 || _set_thread_local_invalid_parameter_handler(0)!=local) return 6;
    _invalid_parameter_noinfo();
    if (hits!=17 || _set_invalid_parameter_handler(0)!=global) return 7;
    *_errno()=5;
    __setusermatherr(math_error);
    if (sqrt(4)!=2 || sqrt(-4)!=12.5 || *_errno()!=5) return 8;
    if (log(0)!=-2 || *_errno()!=34 || hits!=0x1111) return 9;
    *_errno() = 11;
    if (sqrtf(-9)!=8.5f || ldexp(1,1024)!=14 || *_errno()!=11) return 11;
    __setusermatherr(0);
    if (sqrt(-4)==12.5 || hits!=0x111111) return 10;
    return 0xc7215001u;
#endif
    return 0xff;
}
