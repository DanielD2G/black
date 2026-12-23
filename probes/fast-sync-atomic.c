#include <windows.h>
#include <stdint.h>

typedef LONG (WINAPI *Unary)(LONG *);
typedef LONG (WINAPI *Binary)(LONG *, LONG);
typedef LONG (WINAPI *Compare)(LONG *, LONG, LONG);
typedef LONGLONG (WINAPI *Wide)(LONGLONG *, LONGLONG);
typedef void *(WINAPI *Pointer)(void **, void *, void *);

typedef BOOLEAN (WINAPI *Pair)(LONGLONG *, LONGLONG, LONGLONG, LONGLONG *);
static SLIST_HEADER head;
static SLIST_ENTRY first, second;
static LONGLONG pair[2] __attribute__((aligned(16)));

uint64_t entry(void) {
    HMODULE k = GetModuleHandleW(L"kernel32.dll");
#define LOAD(type, name) (type)(uintptr_t)GetProcAddress(k, "Interlocked" #name)
    Unary inc = LOAD(Unary, Increment), dec = LOAD(Unary, Decrement);
    Binary add = LOAD(Binary, ExchangeAdd), xchg = LOAD(Binary, Exchange);
    Compare cmp = LOAD(Compare, CompareExchange);
    Wide add64 = LOAD(Wide, ExchangeAdd64);
    Pointer cas = LOAD(Pointer, CompareExchangePointer);
    if (!inc || !dec || !add || !xchg || !cmp || !add64 || !cas) return 1;
    Pair cas128 = LOAD(Pair, CompareExchange128);
    LONGLONG expected[2] = {0, 0};
    if (!cas128 || !cas128(pair, 3, 2, expected) || pair[1] != 3 || pair[0] != 2) return 7;
    if (cas128(pair, 0, 0, expected) || expected[1] != 3 || expected[0] != 2) return 8;
    InitializeSListHead(&head);
    for (unsigned i = 0; i < 32; ++i) {
        if (InterlockedPushEntrySList(&head, &first) ||
            InterlockedPushEntrySList(&head, &second) != &first ||
            QueryDepthSList(&head) != 2 || InterlockedPopEntrySList(&head) != &second ||
            InterlockedFlushSList(&head) != &first || QueryDepthSList(&head)) return 9;
    }
    LONG n = 0;
    LONGLONG wide = 0x100000000LL;
    void *p = NULL;
    for (int i = 0; i < 20000; ++i) {
        if (inc(&n) != 1 || dec(&n) != 0 || add(&n, -7) != 0) return 2;
        if (cmp(&n, 1, 0) != -7 || cmp(&n, 5, -7) != -7 || xchg(&n, 0) != 5) return 3;
        if (add64(&wide, 1) != 0x100000000LL + i) return 4;
        if (cas(&p, &wide, NULL) || cas(&p, NULL, &wide) != &wide) return 5;
    }
    return n == 0 && !p && wide == 0x100000000LL + 20000 ? 42 : 6;
}
