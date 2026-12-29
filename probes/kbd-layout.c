#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>
#define CHECK(c) do { if (!(c)) return __LINE__; } while (0)

static volatile unsigned changes;
static HKL observed, queried;
static DWORD owner, worker_id;
static HANDLE ready, done;
static HKL us, intl;

static LRESULT CALLBACK on_message(HWND window, UINT id, WPARAM wp, LPARAM lp) {
    if (id == WM_INPUTLANGCHANGE) {
        ++changes;
        observed = (HKL)lp;
        queried = GetKeyboardLayout(0);
        if (wp != ANSI_CHARSET || GetCurrentThreadId() != owner) observed = NULL;
        return 1;
    }
    return DefWindowProcW(window, id, wp, lp);
}

static DWORD WINAPI worker(void *arg) {
    (void)arg;
    CHECK(GetKeyboardLayout(owner) == intl);
    CHECK(GetKeyboardLayout(0) == us);
    CHECK(ActivateKeyboardLayout(intl, 0) == us);
    CHECK(GetKeyboardLayout(worker_id) == intl);
    CHECK(SetEvent(ready));
    CHECK(WaitForSingleObject(done, 5000) == WAIT_OBJECT_0);
    CHECK(GetKeyboardLayout(owner) == us);
    CHECK(GetKeyboardLayout(0) == intl);
    return 0;
}

uint64_t entry(void) {
    owner = GetCurrentThreadId();
    us = GetKeyboardLayout(0);
    CHECK((uintptr_t)us == 0x04090409 && GetKeyboardLayout(owner) == us);
    HKL list[3] = {0, (HKL)2, (HKL)3};
    CHECK(GetKeyboardLayoutList(0, NULL) == 1);
    CHECK(GetKeyboardLayoutList(3, list) == 1 && list[0] == us && list[1] == (HKL)2);
    WCHAR name[9];
    CHECK(GetKeyboardLayoutNameW(name) && name[3] == L'0' && name[8] == 0);
    WNDCLASSW cls = {0};
    cls.hInstance = GetModuleHandleW(NULL);
    cls.lpszClassName = L"BlackLayout";
    cls.lpfnWndProc = on_message;
    CHECK(RegisterClassW(&cls));
    HWND w = CreateWindowExW(0, cls.lpszClassName, L"Keyboard", WS_POPUP|WS_VISIBLE,
                             0, 0, 100, 100, NULL, NULL, cls.hInstance, NULL);
    CHECK(w);
    SetFocus(w);
    CHECK(GetFocus()==w);
    CHECK(ActivateKeyboardLayout(us, 0) == us && changes == 0);
    CHECK(!LoadKeyboardLayoutA("12345678", KLF_ACTIVATE) && !changes);
    intl = LoadKeyboardLayoutW(L"00020409", 0);
    CHECK((uintptr_t)intl == 0xf0010409 && !changes && GetKeyboardLayout(0) == us);
    CHECK(GetKeyboardLayoutList(1, NULL) == 2);
    CHECK(GetKeyboardLayoutList(0, list) == 2);
    CHECK(GetKeyboardLayoutList(1, list) == 1 && list[1] == (HKL)2);
    CHECK(GetKeyboardLayoutList(3, list) == 2 && list[0] == us && list[1] == intl && list[2]==(HKL)3);
    CHECK(ActivateKeyboardLayout(intl, KLF_REORDER) == us);
    CHECK(changes == 1 && observed == intl && queried == intl);
    CHECK(GetKeyboardLayoutList(1, list) == 1 && list[0] == intl);
    CHECK(ActivateKeyboardLayout(intl, 0) == intl && changes==1);
    CHECK(LoadKeyboardLayoutA("00020409", KLF_ACTIVATE) == intl && changes==1);
    char ansi[9];
    CHECK(GetKeyboardLayoutNameA(ansi) && ansi[3] == '2' && ansi[8] == 0);
    CHECK(GetKeyboardLayoutNameW(name) && name[3] == L'2');
    CHECK(VkKeyScanA('a') == 'A' && VkKeyScanW('A') == 0x141);
    CHECK(VkKeyScanExA('+',us) == 0x1bb && VkKeyScanExW(0x4e2d,intl) == -1);
    ready = CreateEventW(NULL, FALSE, FALSE, NULL);
    done = CreateEventW(NULL, FALSE, FALSE, NULL);
    HANDLE t = CreateThread(NULL, 0, worker, NULL, 0, &worker_id);
    CHECK(ready && done && t);
    CHECK(WaitForSingleObject(ready, 5000) == WAIT_OBJECT_0);
    CHECK(changes == 1 && GetKeyboardLayout(worker_id) == intl);
    CHECK(ActivateKeyboardLayout((HKL)HKL_NEXT, 0)==intl);
    CHECK(GetKeyboardLayout(0) == us && GetKeyboardLayout(worker_id)==intl);
    CHECK(changes == 2 && observed == us && queried == us);
    CHECK(!UnloadKeyboardLayout(intl));
    CHECK(SetEvent(done) && WaitForSingleObject(t, 5000) == WAIT_OBJECT_0);
    DWORD code;
    CHECK(GetExitCodeThread(t,&code) && !code);
    CHECK(CloseHandle(t) && CloseHandle(done) && CloseHandle(ready));
    CHECK(GetKeyboardLayout(worker_id) == us && changes == 2);
    CHECK(UnloadKeyboardLayout(intl) && GetKeyboardLayoutList(0,NULL) == 1);
    CHECK(!ActivateKeyboardLayout(intl, 0) && changes == 2);
    CHECK(ActivateKeyboardLayout(HKL_PREV,0)==us && changes ==2);
    CHECK(DestroyWindow(w));
    return 0x484b4c31;
}
