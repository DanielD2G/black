#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

uint64_t entry(void) {
    static const DWORD colors[] = {0x470000, 0x440000, 0x490000, 0x330000};
    HDC src = CreateCompatibleDC(NULL), dst = CreateCompatibleDC(NULL);
    HBITMAP a = CreateBitmap(2, 2, 1, 32, colors);
    HBITMAP b = CreateBitmap(6, 4, 1, 32, NULL);
    HGDIOBJ old_src = SelectObject(src, a), old_dst = SelectObject(dst, b);
    if (!src || !dst || !a || !b || !old_src || !old_dst ||
        !StretchBlt(dst, 5, 3, -6, -4, NULL, 0, 0, 0, 0, WHITENESS) ||
        GetPixel(dst, 0, 0) != 0xffffff ||
        !StretchBlt(dst, 0, 0, 6, 4, NULL, 0, 0, 0, 0, BLACKNESS) ||
        GetPixel(dst, 0, 0) || !StretchBlt(dst, 0, 0, 1, 1, NULL, 0, 0, 0, 0, PATCOPY) ||
        GetPixel(dst, 0, 0) != 0xffffff)
        return 1;
    if (GetStretchBltMode(dst) != BLACKONWHITE ||
        SetStretchBltMode(dst, COLORONCOLOR) != BLACKONWHITE ||
        SetStretchBltMode(dst, 5) || GetLastError() != ERROR_INVALID_PARAMETER ||
        GetStretchBltMode(dst) != COLORONCOLOR || GetStretchBltMode(src) != BLACKONWHITE ||
        GetStretchBltMode(NULL) || SetStretchBltMode(NULL, HALFTONE))
        return 2;
    if (!StretchBlt(dst, -1, 0, 6, 4, src, 0, 0, 2, 2, SRCCOPY))
        return 3;
    for (int y = 0; y < 4; ++y)
        for (int x = 0; x < 6; ++x) {
            DWORD expected = x == 5 ? 0 : colors[(y / 2) * 2 + (x >= 2)] >> 16;
            if (GetPixel(dst, x, y) != expected)
                return 4;
        }
    if (!StretchBlt(dst, 1, 1, 5, 3, dst, 0, 0, 3, 3, SRCCOPY) ||
        GetPixel(dst, 3, 1) != 0x47 || GetPixel(dst, 4, 2) != 0x44 ||
        GetPixel(dst, 3, 3) != 0x49 || GetPixel(dst, 5, 3) != 0x33)
        return 5;
    if (StretchBlt(dst, 0, 0, 1, 1, NULL, 0, 0, 2, 2, SRCCOPY) ||
        StretchBlt(dst, 0, 0, 1, 1, src, 0, 0, 2, 2, 0x12345678) ||
        GetPixel(dst, 0, 0) != 0x47)
        return 6;
    if (!StretchBlt(dst, 0, 0, 1, 1, src, 0, 0, 2, 2, SRCCOPY) ||
        GetPixel(dst, 0, 0) != 0x47 ||
        SetStretchBltMode(dst, WHITEONBLACK) != COLORONCOLOR ||
        !StretchBlt(dst, 0, 0, 1, 1, src, 1, 1, -2, -2, SRCCOPY) ||
        GetPixel(dst, 0, 0) != 0x7f ||
        SetStretchBltMode(dst, BLACKONWHITE) != WHITEONBLACK ||
        !StretchBlt(dst, 0, 0, 1, 1, src, 1, 1, -2, -2, SRCCOPY) ||
        GetPixel(dst, 0, 0) != 0)
        return 7;
    POINT p = {1, 1};
    if (SetStretchBltMode(dst, HALFTONE) != BLACKONWHITE ||
        !SetBrushOrgEx(dst, -3, 7, &p) || p.x || p.y ||
        SetBrushOrgEx(dst, 8, 9, (POINT *)(uintptr_t)-4) ||
        !GetBrushOrgEx(dst, &p) || p.x != -3 || p.y != 7 ||
        !GetBrushOrgEx(src, &p) || p.x || p.y ||
        !SetBrushOrgEx(dst, 0, 0, NULL) || !StretchBlt(dst, 0, 0, 4, 4, src, 0, 0, 2, 2, SRCCOPY) ||
        GetPixel(dst, 1, 0) != 0x46 || GetPixel(dst, 1, 1) != 0x42)
        return 8;
    if (SetStretchBltMode(dst, COLORONCOLOR) != HALFTONE ||
        !StretchBlt(dst, 5, 3, -6, -4, src, 0, 0, 2, 2, SRCCOPY))
        return 9;
    DWORD result = (GetPixel(dst, 5, 3) << 24) | (GetPixel(dst, 0, 3) << 16) |
                   (GetPixel(dst, 5, 0) << 8) | GetPixel(dst, 0, 0);
    if (SelectObject(src, old_src) != a || SelectObject(dst, old_dst) != b ||
        !DeleteObject(a) || !DeleteObject(b) || !DeleteDC(src) || !DeleteDC(dst))
        return 10;
    return result;
}
