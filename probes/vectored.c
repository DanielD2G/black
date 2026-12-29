#include <windows.h>
#include <stdint.h>

static volatile unsigned seen;
static volatile unsigned visits;

static LONG CALLBACK first(EXCEPTION_POINTERS *p)
{
    if (p->ContextRecord && p->ExceptionRecord && (visits == seen))
        ++visits;
    return EXCEPTION_CONTINUE_SEARCH;
}

static LONG CALLBACK handle(EXCEPTION_POINTERS *p)
{
    CONTEXT *c = p->ContextRecord;
    EXCEPTION_RECORD *r = p->ExceptionRecord;
    if ((uintptr_t)r->ExceptionAddress != c->Rip || ((uintptr_t)c & 15)
            || visits != seen + 1 || r->ExceptionFlags || r->ExceptionRecord)
        return EXCEPTION_CONTINUE_SEARCH;
    switch (seen) {
    case 0:
        if (r->ExceptionCode != EXCEPTION_BREAKPOINT || r->NumberParameters != 1
                || r->ExceptionInformation[0] || *(BYTE *)c->Rip != 0xcc)
            return EXCEPTION_CONTINUE_SEARCH;
        c->Rax = 0x1234;
        c->Rip++;
        break;
    case 1:
        if (r->ExceptionCode != EXCEPTION_ILLEGAL_INSTRUCTION || c->Rax != 0x1234
                || *(WORD *)c->Rip != 0x0b0f)
            return EXCEPTION_CONTINUE_SEARCH;
        c->Rip += 2;
        c->Xmm0.Low = 0x5678;
        c->EFlags |= 1;
        break;
    case 2:
        if (r->ExceptionCode != EXCEPTION_PRIV_INSTRUCTION || !(c->EFlags & 1)
                || *(BYTE *)c->Rip != 0xfa || c->Xmm0.Low != 0x5678)
            return EXCEPTION_CONTINUE_SEARCH;
        c->Rip++;
        break;
    case 3:
        if (r->ExceptionCode != EXCEPTION_INT_DIVIDE_BY_ZERO || *(WORD *)c->Rip != 0xf1f7)
            return EXCEPTION_CONTINUE_SEARCH;
        c->Rcx = 2;
        break;
    case 4: case 5: case 6:
        if (r->ExceptionCode != 0x80000001u)
            return EXCEPTION_CONTINUE_SEARCH;
        break;
    default:
        return EXCEPTION_CONTINUE_SEARCH;
    }
    ++seen;
    return EXCEPTION_CONTINUE_EXECUTION;
}

DWORD entry(void)
{
    PVOID second = AddVectoredExceptionHandler(0, handle);
    PVOID before = AddVectoredExceptionHandler(1, first);
    if (!second || !before)
        return 1;
    unsigned result;
    __asm__ volatile ("int3; ud2; cli; xor %%edx,%%edx; xor %%ecx,%%ecx; div %%ecx"
                      : "=a" (result) : : "cc", "memory", "ecx", "edx", "xmm0");
    if (result != 0x91a || visits != 4 || seen != visits)
        return 2;
    DWORD rights[] = {2, 0x20, 0x40};
    for (unsigned i = 0; i < 3; ++i) {
        BYTE *page = VirtualAlloc(NULL, 65536, MEM_RESERVE | MEM_COMMIT, PAGE_GUARD | rights[i]);
        DWORD old;
        if (!page || *(volatile BYTE *)page || seen != 5 + i || *(volatile BYTE *)page ||
            !VirtualProtect(page, 1, 4, &old) || old != rights[i] || !VirtualFree(page, 0, MEM_RELEASE))
            return 4;
    }
    if (!RemoveVectoredExceptionHandler(before) || !RemoveVectoredExceptionHandler(second))
        return 3;
    return 0x56454834;
}
