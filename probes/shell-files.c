#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <shellapi.h>
#include <shlobj.h>
#include <shlwapi.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

DWORD entry(void) {
    HMODULE shell = GetModuleHandleW(L"shell32.dll");
    HRESULT (WINAPI *version)(DLLVERSIONINFO *) = (void *)GetProcAddress(shell, "DllGetVersion");
    DLLVERSIONINFO v = {.cbSize=sizeof(v)};
    CHECK(version && version(&v) == S_OK && v.dwMajorVersion >= 6);
    v.cbSize = 2;
    CHECK(version(&v) == E_INVALIDARG);
    WCHAR path[MAX_PATH];
    CHECK(SHGetFolderPathW(NULL, CSIDL_PERSONAL, NULL, SHGFP_TYPE_CURRENT, path) == S_OK);
    CHECK(path[0] == 'C' && PathFileExistsW(path));
    CHECK(SHGetFolderPathW(NULL, 0x7f, NULL, 0, path) == E_INVALIDARG && !path[0]);
    path[0] = 'x';
    CHECK(SHGetFolderPathW(NULL, CSIDL_APPDATA, NULL, 2, path) == E_INVALIDARG && !path[0]);
    HKEY key;
    CHECK(!RegCreateKeyW(HKEY_CURRENT_USER, L"Software\\DropTest\\Nested", &key));
    CHECK(!RegCloseKey(key));
    CHECK(!SHDeleteKeyW(HKEY_CURRENT_USER, L"Software\\DropTest"));
    CHECK(SHDeleteKeyW(HKEY_CURRENT_USER, L"Software\\DropTest") == ERROR_FILE_NOT_FOUND);

    static const WCHAR file[] = L"C:\\Users\\Player\\Documents\\shell.tmp\0";
    HANDLE f = CreateFileW(file, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, 0, NULL);
    CHECK(f != INVALID_HANDLE_VALUE && CloseHandle(f));
    PIDLIST_ABSOLUTE (WINAPI *create)(LPCSTR) = (void *)GetProcAddress(shell, MAKEINTRESOURCEA(189));
    void (WINAPI *release)(PIDLIST_ABSOLUTE) = (void *)GetProcAddress(shell, MAKEINTRESOURCEA(155));
    CHECK(create && release);
    PIDLIST_ABSOLUTE item = create("C:\\Users\\Player\\Documents\\shell.tmp");
    CHECK(item && item->mkid.cb && FAILED(SHOpenFolderAndSelectItems(item,0,NULL,0)));
    release(item);
    SHFILEOPSTRUCTW op = {.wFunc=FO_DELETE,.pFrom=file,.fFlags=FOF_NO_UI};
    CHECK(!SHFileOperationW(&op) && !op.fAnyOperationsAborted && !PathFileExistsW(file));
    CHECK(SHFileOperationW(&op) != 0 && op.fAnyOperationsAborted);
    HGLOBAL drop = GlobalAlloc(GHND, sizeof(DROPFILES)+16);
    DROPFILES *header = GlobalLock(drop);
    CHECK(header);
    header->pFiles = sizeof(DROPFILES);
    header->fWide = TRUE;
    WCHAR *files = (WCHAR *)(header+1);
    files[0] = 'A'; files[2] = 'B'; files[3] = 'C';
    GlobalUnlock(drop);
    CHECK(DragQueryFileW(drop, 0xffffffff, NULL, 0) == 2);
    CHECK(DragQueryFileW(drop, 1, path, MAX_PATH) == 2 && path[1] == 'C' && !path[2]);
    CHECK(!DragQueryFileW(drop, 2, path, MAX_PATH));
    DragFinish(drop);
    CHECK(!GlobalLock(drop));
    return 0x53484c31;
}
