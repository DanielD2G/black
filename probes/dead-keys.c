#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

static BYTE keys[256];
static HKL intl;

static DWORD WINAPI worker(void *parent) {
    WCHAR chars[2];
    if (GetKeyboardLayout((DWORD)(uintptr_t)parent) != intl ||
        !ActivateKeyboardLayout(intl, 0) || GetKeyboardLayout(0) != intl)
        return 21;
    if (ToUnicode('E', 0x12, keys, chars, 2, 0) != 1 || chars[0] != 'e')
        return 22;
    if (ToUnicodeEx(VK_OEM_3, 0x29, keys, chars, 2, 0, intl) != -1 || chars[0] != 0x60)
        return 23;
    return 0;
}

static int mappings(HKL us) {
    if (MapVirtualKeyExW(VK_OEM_7, MAPVK_VK_TO_CHAR, us) != 0x27 ||
        MapVirtualKeyExA(VK_OEM_7, MAPVK_VK_TO_CHAR, intl) != 0x80000027 ||
        MapVirtualKeyW(VK_OEM_7, MAPVK_VK_TO_CHAR) != 0x80000027 ||
        MapVirtualKeyA(VK_OEM_3, MAPVK_VK_TO_CHAR) != 0x80000060 ||
        MapVirtualKeyExW(VK_OEM_3, MAPVK_VK_TO_CHAR, intl) != 0x80000060 ||
        MapVirtualKeyA('6', MAPVK_VK_TO_CHAR) != '6' ||
        MapVirtualKeyW('A', MAPVK_VK_TO_CHAR) != 'A' ||
        MapVirtualKeyExW(VK_F1, MAPVK_VK_TO_CHAR, intl) ||
        MapVirtualKeyExW(VK_OEM_7, MAPVK_VK_TO_VSC, intl) != 0x28 ||
        MapVirtualKeyExA(0x28, MAPVK_VSC_TO_VK, intl) != VK_OEM_7)
        return 3;
    WCHAR acute[14];
    char grave[7];
    acute[13] = 0x5a5a;
    grave[6] = 'X';
    if (GetKeyNameTextW(0x28 << 16, acute, 13) != 12 || acute[12] || acute[13] != 0x5a5a ||
        GetKeyNameTextA(0x29 << 16, grave, 6) != 5 || grave[5] || grave[6] != 'X')
        return 4;
    for (int i = 0; i < 12; ++i)
        if (acute[i] != L"ACUTE ACCENT"[i]) return 5;
    for (int i = 0; i < 5; ++i)
        if (grave[i] != "GRAVE"[i]) return 6;
    return 0;
}

uint64_t entry(void) {
    HKL us = GetKeyboardLayout(0);
    if ((uintptr_t)us != 0x04090409 || MapVirtualKeyW(VK_OEM_7, MAPVK_VK_TO_CHAR) != 0x27)
        return 1;
    intl = LoadKeyboardLayoutW(L"00020409", KLF_ACTIVATE);
    if ((uintptr_t)intl != 0xf0010409 || GetKeyboardLayout(0) != intl)
        return 2;
    int result = mappings(us);
    if (result) return result;
    WCHAR chars[4] = {0, 0, 0x5555, 0x5555};
    if (ToUnicodeEx(VK_OEM_7, 0x28, keys, chars, 2, 4, intl) != -1 ||
        chars[0] != 0x27 || chars[1] || chars[2] != 0x5555 ||
        ToUnicode('E', 0x12, keys, chars, 2, 0) != 1 || chars[0] != 'e')
        return 7;
    if (ToUnicode(VK_OEM_7, 0x28, keys, chars, 2, 0) != -1 ||
        ToUnicodeEx(VK_F1, 0x3b, keys, chars, 2, 0, intl) ||
        ToUnicode('E', 0x8012, keys, chars, 2, 0) ||
        ToUnicodeEx('E', 0x12, keys, chars, 2, 4, intl) != 1 || chars[0] != 0xe9)
        return 8;
    HANDLE thread = CreateThread(NULL, 0, worker, (void *)(uintptr_t)GetCurrentThreadId(), 0, NULL);
    DWORD code;
    if (!thread || WaitForSingleObject(thread, INFINITE) != WAIT_OBJECT_0 ||
        !GetExitCodeThread(thread, &code) || !CloseHandle(thread))
        return 9;
    if (code) return code;
    if (ToUnicode('C', 0x2e, keys, chars, 2, 0) != 1 || chars[0] != 0xe7)
        return 10;
    keys[VK_SHIFT] = 0x80;
    if (ToUnicode(VK_OEM_3, 0x29, keys, chars, 2, 0) != -1 || chars[0] != '~')
        return 11;
    keys[VK_SHIFT] = 0;
    keys[VK_CAPITAL] = 1;
    if (ToUnicodeEx('N', 0x31, keys, chars, 2, 0, intl) != 1 || chars[0] != 0xd1)
        return 12;
    keys[VK_CAPITAL] = 0;
    if (ToUnicode(VK_OEM_3, 0x29, keys, chars, 2, 0) != -1 ||
        ToUnicode(VK_SPACE, 0x39, keys, chars, 2, 0) != 1 || chars[0] != 0x60 ||
        ToUnicode(VK_OEM_7, 0x28, keys, chars, 2, 0) != -1 ||
        ToUnicode('X', 0x2d, keys, chars, 2, 0) != 2 ||
        chars[0] != 0x27 || chars[1] != 'x' || chars[2] != 0x5555)
        return 13;
    if (ToUnicode(VK_OEM_3, 0x29, keys, chars, 1, 0) != -1 ||
        ToUnicode(VK_OEM_7, 0x28, keys, chars, 3, 0) != 2 ||
        chars[0] != 0x60 || chars[1] != 0x27 || chars[2] || chars[3] != 0x5555)
        return 14;
    if (ActivateKeyboardLayout(us, 0) != intl || GetKeyboardLayout(0) != us ||
        ToUnicode(VK_OEM_7, 0x28, keys, chars, 1, 0) != 1 || chars[0] != 0x27 ||
        MapVirtualKeyA(VK_OEM_3, MAPVK_VK_TO_CHAR) != 0x60)
        return 15;
    return 0x4b455944;
}
