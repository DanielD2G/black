#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <oleauto.h>
#include <propidl.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

DWORD entry(void) {
    static const WCHAR data[] = {L'x', 0, 0x20ac};
    HMODULE dll = GetModuleHandleW(L"oleaut32.dll");
    UINT (WINAPI *length)(BSTR) = (void *)GetProcAddress(dll, MAKEINTRESOURCEA(7));
    CHECK(length && length(NULL) == 0);
    BSTR b = SysAllocStringLen(data, 3);
    CHECK(b && length(b) == 3 && b[0] == L'x' && !b[1] && b[2] == 0x20ac && !b[3]);
    PROPVARIANT source = {.vt = VT_BSTR, .bstrVal = b}, dest = {0};
    CHECK(PropVariantCopy(&dest, &source) == S_OK && dest.bstrVal != b);
    CHECK(PropVariantClear(&source) == S_OK && SysStringLen(dest.bstrVal) == 3);
    CHECK(PropVariantClear(&dest) == S_OK && !dest.vt);

    VARIANT v, w;
    VariantInit(&v);
    VariantInit(&w);
    v.vt = VT_BSTR;
    v.bstrVal = SysAllocString(L"-42");
    CHECK(VariantChangeType(&w, &v, 0, VT_I4) == S_OK && w.lVal == -42);
    CHECK(VariantChangeType(&w, &w, 0, VT_UI1) == DISP_E_OVERFLOW && w.lVal == -42);
    CHECK(VariantChangeType(&w, &w, 0, VT_BSTR) == S_OK && SysStringLen(w.bstrVal) == 3);
    CHECK(VariantClear(&w) == S_OK && VariantClear(&v) == S_OK);
    SysFreeString(NULL);
    SAFEARRAYBOUND bounds[] = {{3, -1}, {4, 10}};
    SAFEARRAY *sa = SafeArrayCreate(VT_UI4, 2, bounds);
    LONG n = 0;
    VARTYPE vt;
    CHECK(sa && SafeArrayGetDim(sa) == 2 && sa->cbElements == 4 && sa->rgsabound[0].cElements == 4);
    CHECK(SafeArrayGetLBound(sa, 1, &n) == S_OK && n == -1);
    CHECK(SafeArrayGetUBound(sa, 2, &n) == S_OK && n == 13);
    CHECK(SafeArrayGetUBound(sa, 0, &n) == DISP_E_BADINDEX);
    CHECK(SafeArrayGetVartype(sa, &vt) == S_OK && vt == VT_UI4);
    DWORD *p;
    CHECK(SafeArrayAccessData(sa, (void **)&p) == S_OK && p && !p[11]);
    p[11] = 91;
    CHECK(SafeArrayDestroy(sa) == DISP_E_ARRAYISLOCKED && sa->cLocks == 1);
    CHECK(SafeArrayUnaccessData(sa) == S_OK);
    CHECK(SafeArrayAccessData(sa, (void **)&p) == S_OK && p[11] == 91);
    CHECK(SafeArrayUnaccessData(sa) == S_OK && FAILED(SafeArrayUnaccessData(sa)));
    CHECK(SafeArrayDestroy(sa) == S_OK);
    return 0x4f4c4541;
}
