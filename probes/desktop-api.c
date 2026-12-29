#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0a00
#include <windows.h>
#include <shellapi.h>
#include <commctrl.h>
#include <uxtheme.h>
#include <imm.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define PROC(d, n) ((void *)GetProcAddress(d, #n))
static const WCHAR name[] = L"DesktopControls";
static LRESULT CALLBACK window_proc(HWND h, UINT msg, WPARAM w, LPARAM l) {
    if (msg == WM_APP) return w + l;
    return DefWindowProcW(h, msg, w, l);
}
static LRESULT CALLBACK message_hook(int code, WPARAM remove, LPARAM arg) {
    MSG *message = (MSG *)arg;
    if (code == HC_ACTION && remove && message->message == WM_APP) message->wParam += 1;
    return CallNextHookEx(NULL, code, remove, arg);
}
static DWORD WINAPI check_dpi(void *ctx) {
    if (GetThreadDpiAwarenessContext() != DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE) return 1;
    if (!SetThreadDpiAwarenessContext(ctx) || GetThreadDpiAwarenessContext() != ctx) return 2;
    return 0;
}

DWORD entry(void) {
    HMODULE core = LoadLibraryW(L"shcore.dll");
    HRESULT (WINAPI *get_dpi)(HMONITOR, int, UINT *, UINT *) = PROC(core, GetDpiForMonitor);
    HRESULT (WINAPI *set_dpi)(int) = PROC(core, SetProcessDpiAwareness);
    CHECK(core && get_dpi && set_dpi && set_dpi(7) == E_INVALIDARG);
    CHECK(set_dpi(2) == S_OK && set_dpi(1) == E_ACCESSDENIED);
    UINT x=0,y=0;
    HMONITOR m = MonitorFromPoint((POINT){0,0}, MONITOR_DEFAULTTONULL);
    CHECK(m && get_dpi(m, 0, &x, &y) == S_OK && x == 96 && x == y);
    CHECK(FAILED(get_dpi(m, 3, &x, &y)));
    CHECK(SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_UNAWARE));
    HANDLE t = CreateThread(NULL, 0, check_dpi, DPI_AWARENESS_CONTEXT_SYSTEM_AWARE, 0, NULL);
    DWORD code = 999;
    CHECK(t && WaitForSingleObject(t, 5000) == WAIT_OBJECT_0 && GetExitCodeThread(t, &code) && !code);
    CloseHandle(t);
    CHECK(GetThreadDpiAwarenessContext() == DPI_AWARENESS_CONTEXT_UNAWARE);
    LOGFONTW font;
    CHECK(SystemParametersInfoForDpi(SPI_GETICONTITLELOGFONT, sizeof(font), &font, 0, 192));
    CHECK(font.lfHeight == -24 && GetSystemMetricsForDpi(SM_CXICON, 192) == 64);
    CHECK(!SystemParametersInfoForDpi(0xdead, 0, NULL, 0, 96));
    POINTER_INPUT_TYPE type;
    CHECK(GetPointerType(1, &type) && type == PT_MOUSE);
    CHECK(!GetPointerType(99, &type) && GetLastError() == ERROR_INVALID_PARAMETER);

    WNDCLASSW wc = {.lpfnWndProc=window_proc, .lpszClassName=name};
    CHECK(RegisterClassW(&wc));
    WNDCLASSEXW cls = {.cbSize=sizeof(cls)};
    CHECK(GetClassInfoExW(NULL, name, &cls) && cls.lpfnWndProc == window_proc);
    HWND h = CreateWindowExW(WS_EX_LAYERED, name, L"test", 0, 0, 0, 100, 80, NULL, NULL, NULL, NULL);
    HWND child = CreateWindowW(name, NULL, WS_CHILD, 0,0,20,20,h,(HMENU)12,NULL,NULL);
    CHECK(h && child && GetTopWindow(h) == child && GetWindow(h, GW_CHILD) == child);
    CHECK(GetDlgItem(h, 12) == child && !GetDlgItem(h, 13) && GetLastError() == ERROR_CONTROL_ID_NOT_FOUND);
    CHECK(CheckDlgButton(h, 12, BST_CHECKED) && IsDlgButtonChecked(h, 12) == BST_CHECKED);
    CHECK(SetDlgItemTextA(h, 12, "abc") && GetWindowTextLengthW(child) == 3);
    CHECK(SetDlgItemTextW(h, 12, L"X") && GetWindowTextLengthW(child) == 1);
    CHECK(SendDlgItemMessageW(h, 12, WM_APP, 19, 23) == 42);
    HHOOK hook = SetWindowsHookExW(WH_GETMESSAGE, message_hook, NULL, GetCurrentThreadId());
    MSG msg;
    CHECK(hook && PostMessageW(h, WM_APP, 21, 0));
    CHECK(PeekMessageW(&msg, h, WM_APP, WM_APP, PM_REMOVE) && msg.wParam == 22);
    CHECK(UnhookWindowsHookEx(hook) && !UnhookWindowsHookEx(hook));
    CHECK(!EndDialog(NULL, 0) && GetLastError() == ERROR_INVALID_WINDOW_HANDLE);
    CHECK(MessageBoxW(NULL, L"Decline", NULL, MB_YESNO) == IDNO);
    CHECK(SetLayeredWindowAttributes(h,0,125,LWA_ALPHA) && !SetLayeredWindowAttributes(child,0,1,LWA_ALPHA));
    CHECK(EnableThemeDialogTexture(h, ETDT_ENABLETAB) == S_OK && IsThemeDialogTextureEnabled(h));
    DragAcceptFiles(h, TRUE);
    CHECK(GetWindowLongW(h, GWL_EXSTYLE) & WS_EX_ACCEPTFILES);
    HCURSOR shared = LoadCursorW(NULL, MAKEINTRESOURCEW(32512));
    HCURSOR copy = CopyImage(shared, IMAGE_CURSOR, 0, 0, 0);
    CHECK(copy && copy != shared && DestroyCursor(copy) && !DestroyCursor(copy));
    HMODULE imm = LoadLibraryW(L"imm32.dll");
    void *(WINAPI *lock_context)(HIMC) = PROC(imm, ImmLockIMC);
    BOOL (WINAPI *unlock_context)(HIMC) = PROC(imm, ImmUnlockIMC);
    void *(WINAPI *lock_block)(HANDLE) = PROC(imm, ImmLockIMCC);
    BOOL (WINAPI *unlock_block)(HANDLE) = PROC(imm, ImmUnlockIMCC);
    HIMC imc = ImmGetContext(h);
    CHECK(imc && lock_context && unlock_context && lock_block && unlock_block && !lock_context(NULL));
    CHECK(ImmSetCompositionStringW(imc, SCS_SETSTR, L"abc", 6, NULL, 0));
    BYTE *view = lock_context(imc);
    CHECK(view);
    HANDLE block = *(HANDLE *)(view+288);
    DWORD *data = lock_block(block);
    CHECK(data && data[11] == 3 && *(WCHAR *)((BYTE *)data+data[12]) == 'a');
    unlock_block(block);
    CHECK(unlock_context(imc) && ImmReleaseContext(h, imc));
    CHECK(DestroyWindow(child) && DestroyWindow(h));
    SetLastError(0);
    DisableProcessWindowsGhosting();
    CHECK(!GetLastError());
    HMODULE common = LoadLibraryW(L"comctl32.dll");
    HRESULT (WINAPI *dialog)(const TASKDIALOGCONFIG *,int *,int *,BOOL *) = PROC(common, TaskDialogIndirect);
    TASKDIALOGCONFIG config = {.cbSize=sizeof(config),.dwCommonButtons=TDCBF_OK_BUTTON|TDCBF_CANCEL_BUTTON};
    int choice = -1;
    CHECK(dialog && dialog(&config,&choice,NULL,NULL) == S_OK && choice == IDCANCEL);
    config.cbSize = 0;
    CHECK(dialog(&config,&choice,NULL,NULL) == E_INVALIDARG);
    return 0x44534b31;
}
