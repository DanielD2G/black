#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

_Static_assert(sizeof(BITMAP) == 32 && sizeof(LOGFONTW) == 92, "GDI x64 ABI");

static int text_test(HDC dc);

static int resources(HMODULE self) {
    HRSRC h = FindResourceW(NULL, MAKEINTRESOURCEW(201), MAKEINTRESOURCEW(2));
    if (!h || FindResourceA(self, "#201", "#2") != h || SizeofResource(self, h) != 66)
        return 41;
    HGLOBAL data = LoadResource(NULL, h);
    const BITMAPINFOHEADER *dib = LockResource(data);
    if (!data || (const void *)dib != (const void *)data || dib->biWidth != 3 ||
        dib->biHeight != 2 || LoadResource(self, h) != data || FreeResource(data))
        return 42;
    h = FindResourceW(self, L"lAbEl", L"payload");
    if (!h || h != FindResourceExA(NULL, "PAYLOAD", "label", 0x409) ||
        SizeofResource(NULL, h) != 6 || *(DWORD *)LoadResource(NULL, h) != 0x12345678)
        return 43;
    HRSRC fr = FindResourceExW(self, L"payload", L"LABEL", 0x40c);
    if (!fr || fr == h || SizeofResource(self, fr) != 4 ||
        *(DWORD *)LockResource(LoadResource(self, fr)) != 0x13243546)
        return 44;
    if (FindResourceA(NULL, "LABEL", "absent") || GetLastError() != ERROR_RESOURCE_TYPE_NOT_FOUND ||
        FindResourceA(self, "other", "PAYLOAD") || GetLastError() != ERROR_RESOURCE_NAME_NOT_FOUND ||
        FindResourceExA(self, "PAYLOAD", "LABEL", 0x411) || GetLastError() != ERROR_RESOURCE_LANG_NOT_FOUND)
        return 45;
    if (LoadResource(NULL, (HRSRC)((uintptr_t)h + 1)) || SizeofResource((HMODULE)1, h))
        return 46;
    return 0;
}

uint64_t entry(void) {
    HMODULE self = GetModuleHandleW(NULL);
    int failure = resources(self);
    if (failure) return failure;
    HDC screen = GetDC(NULL);
    HDC src = CreateCompatibleDC(screen);
    HDC dst = CreateCompatibleDC(NULL);
    if (!self || !src || !dst || !screen || GetObjectType(src) != OBJ_MEMDC ||
        GetObjectType(screen) != OBJ_DC || DeleteDC(screen) || ReleaseDC(NULL, src))
        return 1;
    HBITMAP input = LoadBitmapW(self, MAKEINTRESOURCEW(201));
    BITMAP data;
    if (!input || GetObjectType(input) != OBJ_BITMAP ||
        GetObjectW(input, 0, NULL) != sizeof(data) ||
        GetObjectW(input, sizeof(data), &data) != sizeof(data) || data.bmType || data.bmWidth != 3 ||
        data.bmHeight != 2 || data.bmWidthBytes != 12 || data.bmPlanes != 1 ||
        data.bmBitsPixel != 32 || data.bmBits)
        return 2;
    if (GetObjectW(input, 31, &data) || GetObjectW(NULL, 32, &data) ||
        LoadBitmapW(self, MAKEINTRESOURCEW(202)) || LoadBitmapW(self, MAKEINTRESOURCEW(203)) ||
        CreateCompatibleBitmap(screen, 1000000, 1000000))
        return 3;
    HBITMAP mono = CreateCompatibleBitmap(src, 17, 8);
    if (!mono || !GetObjectW(mono, 32, &data) || data.bmBitsPixel != 1 ||
        data.bmWidthBytes != 4 || !DeleteObject(mono))
        return 4;
    HGDIOBJ previous = SelectObject(src, input);
    if (!previous || SelectObject(dst, input) || DeleteObject(input) ||
        GetCurrentObject(src, OBJ_BITMAP) != input ||
        GetPixel(src, 0, 0) != RGB(255, 0, 0) || GetPixel(src, 1, 0) != RGB(0, 255, 0) ||
        GetPixel(src, 2, 0) != RGB(0, 0, 255) || GetPixel(src, 0, 1) != RGB(255, 255, 255) ||
        GetPixel(src, 2, 1) != RGB(255, 255, 0))
        return 5;
    HBITMAP target = CreateCompatibleBitmap(screen, 208, 96);
    HGDIOBJ old = SelectObject(dst, target);
    if (!old || !PatBlt(dst, 0, 0, 208, 96, WHITENESS) ||
        !BitBlt(dst, 4, 3, 3, 2, src, 0, 0, SRCCOPY) ||
        !BitBlt(dst, 4, 4, 3, 2, dst, 4, 3, SRCCOPY) ||
        GetPixel(dst, 6, 4) != RGB(0, 0, 255) || GetPixel(dst, 6, 5) != RGB(255, 255, 0) ||
        !BitBlt(dst, -1, -1, 3, 2, src, 0, 0, SRCCOPY) || GetPixel(dst, 0, 0) != 0 ||
        GetPixel(dst, 1, 0) != RGB(255, 255, 0) || BitBlt(dst, 0, 0, 3, 3, src, 0, 0, SRCCOPY))
        return 6;
    HBITMAP named = LoadImageW(self, L"NAMED", IMAGE_BITMAP, 4, 1, 0);
    if (!named || SelectObject(src, named) != input || GetPixel(src, 0, 0) != RGB(0xab, 0xcd, 0xef) ||
        GetPixel(src, 3, 0) != RGB(0x12, 0x34, 0x56) || GetPixel(src, 4, 0) != CLR_INVALID ||
        SelectObject(src, previous) != named || !DeleteObject(named) || !DeleteObject(input))
        return 7;
    HDC second = GetDC(NULL);
    if (!second || !BitBlt(screen, 4, 4, 3, 2, dst, 4, 4, SRCCOPY) ||
        GetPixel(second, 6, 5) != RGB(255, 255, 0) || !ReleaseDC(NULL, second))
        return 19;
    int result = text_test(dst);
    if (result)
        return result;
    if (SelectObject(dst, old) != target || !DeleteObject(target) || DeleteObject(target) ||
        !DeleteDC(src) || !DeleteDC(dst) || !ReleaseDC(NULL, screen))
        return 8;
    return 0x47444931;
}

static int text_test(HDC dc) {
    HFONT font = CreateFontW(-22, 0, 0, 0, 400, FALSE, FALSE, FALSE, DEFAULT_CHARSET,
                              OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, ANTIALIASED_QUALITY,
                              DEFAULT_PITCH, L"Arial");
    LOGFONTW data;
    if (!font || GetObjectW(font, sizeof(data), &data) != sizeof(data) ||
        data.lfHeight != -22 || data.lfWeight != 400 || data.lfFaceName[0] != 'A' ||
        data.lfFaceName[4] != 'l' || data.lfFaceName[5])
        return 9;
    HGDIOBJ old = SelectObject(dc, font);
    if (!old || DeleteObject(font) || GetCurrentObject(dc, OBJ_FONT) != font ||
        SetBkMode(dc, TRANSPARENT) != OPAQUE || SetTextColor(dc, RGB(240, 0, 0)) ||
        GetTextColor(dc) != RGB(240, 0, 0) || GetBkMode(dc) != TRANSPARENT)
        return 10;
    RECT box = {6, 8, 6, 8};
    SIZE size, legacy;
    const WCHAR *line = L"Árbol 09";
    const UINT flags = DT_SINGLELINE | DT_NOPREFIX;
    if (!GetTextExtentPoint32W(dc, line, 8, &size) || size.cx < 35 || size.cy < 14 ||
        !GetTextExtentPointW(dc, line, 8, &legacy) || legacy.cx != size.cx || legacy.cy != size.cy ||
        DrawTextW(dc, line, -1, &box, flags | DT_CALCRECT) != size.cy ||
        box.right != box.left + size.cx || box.bottom != box.top + size.cy)
        return 12;
    RECT wrapped = {0, 0, size.cx + 3, 0};
    if (DrawTextW(dc, L"Árbol 09 Árbol 09", -1, &wrapped, DT_WORDBREAK | DT_CALCRECT) !=
            size.cy * 2 ||
        wrapped.bottom != size.cy * 2)
        return 13;
    RECT clip = {10, 8, 200, 58};
    if (!PatBlt(dc, 0, 0, 208, 96, BLACKNESS) ||
        DrawTextW(dc, line, -1, &clip, flags | DT_CENTER | DT_VCENTER) <= 0)
        return 14;
    int red = 0, antialias = 0;
    for (int y = 6; y < 60; y += 2) {
        for (int x = 8; x < 204; x += 2) {
            COLORREF pixel = GetPixel(dc, x, y);
            if (!pixel)
                continue;
            if (pixel > 240 || x < clip.left || x >= clip.right || y < clip.top ||
                y >= clip.bottom)
                return 15;
            red++;
            antialias += pixel < 240;
        }
    }
    if (red < 18 || antialias < 3)
        return 16;
    if (SetBkMode(dc, OPAQUE) != TRANSPARENT || SetBkColor(dc, RGB(1, 2, 3)) != RGB(255, 255, 255))
        return 17;
    RECT opaque = {10, 61, 40, 95};
    if (!DrawTextW(dc, L" a", 2, &opaque, flags) || GetPixel(dc, 10, 61) != RGB(1, 2, 3) ||
        GetPixel(dc, 9, 61) != RGB(0, 0, 0))
        return 18;
    if (SelectObject(dc, old) != font || !DeleteObject(font))
        return 11;
    return 0;
}
