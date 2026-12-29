// Compile with the Microsoft ABI so __C_specific_handler runs the filters.
#define IN __declspec(dllimport)
IN void *VirtualAlloc(void *, unsigned long long, unsigned, unsigned);
IN int VirtualProtect(void *, unsigned long long, unsigned, unsigned *);
IN void *AddVectoredExceptionHandler(unsigned, long (*)(void **));
IN int RemoveVectoredExceptionHandler(void *);

static volatile int stage, vectors;
static unsigned char *page;
static unsigned long long saved_sp;

static long observe(void **p) {
    if (*(unsigned *)p[0] == 0xc0000005)
        ++vectors;
    return 0;
}

static int filter(void **p) {
    unsigned *record = p[0];
    unsigned long long *info = p[0], *ctx = p[1];
    if (record[1] || ctx[31] != info[2] || ctx[19] != saved_sp)
        return 0;
    switch (stage) {
    case 0:
        if (record[0] != 0xc0000094 || *(unsigned short *)ctx[31] != 0xf1f7)
            return 0;
        ctx[16] = 2;
        break;
    case 1:
        if (record[0] != 0xc000001d || *(unsigned short *)ctx[31] != 0x0b0f)
            return 0;
        ctx[31] += 2;
        break;
    case 2:
        if (record[0] != 0x80000003 || record[6] != 1 || *(unsigned char *)ctx[31] != 0xcc)
            return 0;
        ++ctx[31];
        break;
    case 3:
        if (record[0] != 0x80000001 || record[6] != 2 || info[4] != 1 || info[5] != (unsigned long long)page)
            return 0;
        break; // Retry the store after the guard has been consumed.
    case 4:
    case 5:
        return record[0] == 0xc0000005 && record[6] == 2 && !info[4] && info[5] == 8;
    default:
        return 0;
    }
    ++stage;
    return -1;
}

__declspec(noinline) static unsigned faults(void) {
    unsigned result;
    __asm__ volatile("movq %%rsp, %0; xor %%edx, %%edx; xor %%ecx, %%ecx; div %%ecx; ud2; int3; movb $42, (%3)"
                     : "=m"(saved_sp), "=a"(result) : "a"(84), "r"(page) : "rcx", "rdx", "cc", "memory");
    return result;
}

__declspec(noinline) static void invalid(void) {
    __asm__ volatile("movq %%rsp, %0; movl 8, %%eax" : "=m"(saved_sp) : : "eax", "memory");
}

int entry(void) {
    unsigned old;
    page = VirtualAlloc(0, 4096, 0x3000, 4);
    if (!page || !VirtualProtect(page, 4096, 0x104, &old))
        return 1;
    void *token = 0;
    __try {
        if (faults() != 42 || *page != 42 || stage != 4)
            return 2;
        invalid();
        return 3;
    } __except (filter(__exception_info())) {
        if (stage++ != 4)
            return 4;
    }
    token = AddVectoredExceptionHandler(1, observe);
    __try {
        invalid();
    } __except (filter(__exception_info())) {
        if (stage == 5 && vectors == 1 && RemoveVectoredExceptionHandler(token))
            return 42;
    }
    return 5;
}
