#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <imm.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

static volatile unsigned starts, ends, commits, changes, activated, deactivated;
static const WCHAR name[] = L"InputContext";

static LRESULT CALLBACK procedure(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    if (msg == WM_NCCREATE) return TRUE;
    if (msg == WM_IME_STARTCOMPOSITION) ++starts;
    if (msg == WM_IME_ENDCOMPOSITION) ++ends;
    if (msg == WM_IME_COMPOSITION && (lp & GCS_RESULTSTR)) {
        HIMC ctx = ImmGetContext(hwnd);
        WCHAR result[2];
        if (ctx && ImmGetCompositionStringW(ctx, GCS_RESULTSTR, result, sizeof(result)) == 4 &&
            result[0] == 0xe9 && result[1] == 0x6c34 && ImmReleaseContext(hwnd, ctx)) ++commits;
    }
    if (msg == WM_IME_COMPOSITION && (lp & GCS_COMPSTR)) ++changes;
    if (msg == WM_IME_SETCONTEXT) {
        if (wp) ++activated;
        else ++deactivated;
    }
    return 0;
}

uint64_t entry(void) {
    WNDCLASSW wc = {.lpfnWndProc = procedure, .lpszClassName = name};
    CHECK(RegisterClassW(&wc));
    HWND parent = CreateWindowW(name, NULL, WS_VISIBLE, 0, 0, 100, 50, NULL, NULL, NULL, NULL);
    HWND child = CreateWindowW(name, NULL, WS_CHILD, 0, 0, 32, 32, parent, NULL, NULL, NULL);
    CHECK(parent && child && GetFocus() == parent);
    HIMC original = ImmGetContext(parent), h = ImmCreateContext();
    CHECK(original && h && original != h && ImmGetContext(child) == original);
    CHECK(ImmReleaseContext(parent, original));
    CHECK(!ImmAssociateContextEx(NULL, NULL, 0));
    CHECK(ImmAssociateContext(parent, NULL) == original && !ImmGetContext(parent));
    CHECK(ImmAssociateContextEx(parent, h, IACE_IGNORENOCONTEXT) && !ImmGetContext(parent));
    CHECK(ImmAssociateContextEx(parent, h, 0) && ImmGetContext(parent) == h);
    CHECK(activated == 2 && deactivated == 2);
    CHECK(ImmAssociateContextEx(parent, NULL, IACE_CHILDREN) && !ImmGetContext(child));
    CHECK(ImmAssociateContextEx(child, NULL, IACE_DEFAULT) && ImmGetContext(child) == original);
    CHECK(ImmGetContext(parent) == h && !ImmDestroyContext(h));
    DWORD conv = 42, sentence = 99;
    CHECK(ImmGetConversionStatus(h, &conv, &sentence) && !conv && !sentence);
    COMPOSITIONFORM in = {.dwStyle = CFS_POINT, .ptCurrentPos = {14, 22}}, out;
    CHECK(!ImmGetCompositionWindow(h, &out));
    CHECK(ImmSetCompositionWindow(h, &in) && ImmGetCompositionWindow(h, &out));
    CHECK(out.dwStyle == CFS_POINT && out.ptCurrentPos.y == 22);
    CANDIDATEFORM cand = {.dwIndex = 3, .dwStyle = CFS_CANDIDATEPOS, .ptCurrentPos = {51, 13}};
    CHECK(ImmSetCandidateWindow(h, &cand));
    cand.dwIndex = 4;
    CHECK(!ImmSetCandidateWindow(h, &cand) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(ImmGetCandidateWindow(h, 3, &cand) && cand.dwIndex == 3 && cand.ptCurrentPos.x == 51);
    CHECK(!ImmGetCandidateListW(h, 0, NULL, 0) && !ImmGetIMEFileNameA(NULL, NULL, 0));

    WCHAR text[] = {0x00e9, 0x6c34, 0}, buf[3] = {0, 42, 99};
    CHECK(ImmSetCompositionStringW(h, SCS_SETSTR, text, sizeof(text), NULL, 0));
    CHECK(starts == 1 && changes == 1 && !ends);
    CHECK(ImmGetCompositionStringW(h, GCS_COMPSTR, NULL, 0) == 4);
    CHECK(ImmGetCompositionStringW(h, GCS_COMPSTR, buf, 2) == 2 && buf[0] == text[0] && buf[1] == 42);
    CHECK(ImmGetCompositionStringW(h, GCS_CURSORPOS, NULL, 0) == 2);
    DWORD clause[2] = {1, 9};
    CHECK(ImmGetCompositionStringW(h, GCS_COMPCLAUSE, clause, 8) == 8 && !clause[0] && clause[1] == 2);
    CHECK(!ImmSetCompositionStringW(h, SCS_SETSTR, text, 3, NULL, 0));
    CHECK(!ImmSetCompositionStringW(h, SCS_SETSTR, text, 2, text, 4) && GetLastError() == ERROR_NOT_SUPPORTED);
    CHECK(!ImmNotifyIME(h, NI_COMPOSITIONSTR, CPS_CONVERT, 0));
    CHECK(ImmNotifyIME(h, NI_COMPOSITIONSTR, CPS_COMPLETE, 0) && ends == 1 && commits == 1);
    CHECK(!ImmGetCompositionStringW(h, GCS_COMPSTR, NULL, 0));
    CHECK(ImmGetCompositionStringW(h, GCS_RESULTSTR, buf, sizeof(buf)) == 4);
    CHECK(buf[0] == text[0] && buf[1] == text[1] && buf[2] == 99);
    CHECK(ImmSetCompositionStringW(h, SCS_SETSTR, text, 4, NULL, 0));
    CHECK(ImmNotifyIME(h, NI_COMPOSITIONSTR, CPS_CANCEL, 0));
    CHECK(ImmNotifyIME(h, NI_COMPOSITIONSTR, CPS_CANCEL, 0));
    CHECK(ends == 2 && starts == 2 && commits == 1 && !ImmGetCompositionStringW(h, GCS_COMPSTR, NULL, 0));
    CHECK(ImmSetCompositionStringW(h, SCS_SETSTR, NULL, 128, NULL, 128));
    CHECK(!ImmGetCompositionStringW(h, GCS_COMPSTR, NULL, 0));
    CHECK(ImmAssociateContext(parent, original) == h && ImmDestroyContext(h));
    CHECK(!ImmNotifyIME(h, NI_COMPOSITIONSTR, CPS_CANCEL, 0) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(!ImmNotifyIME(NULL, NI_COMPOSITIONSTR, CPS_CANCEL, 0) && GetLastError() == ERROR_SUCCESS);
    CHECK(DestroyWindow(child) && DestroyWindow(parent));
    CHECK(!ImmGetContext(parent));
    return 0x617706;
}
