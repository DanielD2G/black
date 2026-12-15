#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

_Static_assert(sizeof(BITMAP) == 32 && sizeof(LOGBRUSH) == 16 && sizeof(LOGFONTA) == 60,
               "GDI x64 ABI");

struct info {
    BITMAPINFOHEADER header;
    DWORD masks[3], guard;
};

static int read_color(HDC dc, HBITMAP bitmap) {
    struct info info = {.header.biSize = sizeof(BITMAPINFOHEADER), .guard = 0x12345678};
    BITMAPINFO *bmi = (BITMAPINFO *)&info;
    BITMAPINFOHEADER *h = &info.header;
    if (GetDIBits(dc, bitmap, 0, 0, NULL, bmi, DIB_RGB_COLORS) != 3 ||
        h->biWidth != 3 || h->biHeight != 3 || h->biPlanes != 1 || h->biBitCount != 32 ||
        h->biCompression != BI_BITFIELDS || h->biSizeImage != 36 || info.masks[0])
        return 11;
    DWORD out[11] = {0};
    out[0] = out[10] = 0xacbd1234;
    if (GetDIBits(dc, bitmap, 0, 9, out + 1, bmi, DIB_RGB_COLORS) != 3 ||
        info.masks[0] != 0xff0000 || info.masks[1] != 0xff00 || info.masks[2] != 0xff ||
        info.guard != 0x12345678 || out[0] != 0xacbd1234 || out[10] != 0xacbd1234)
        return 12;
    static const DWORD expected[9] = {
        0x00112233, 0x00112233, 0x00203040,
        0x00112233, 0x00112233, 0x00aabbcc,
        0x00556677, 0x00556677, 0x80123456
    };
    for (int i = 0; i < 9; ++i)
        if (out[i + 1] != expected[i])
            return 13;
    h->biHeight = -3;
    h->biCompression = BI_RGB;
    h->biBitCount = 24;
    unsigned char bytes[26];
    bytes[0] = bytes[25] = 0x7b;
    if (GetDIBits(dc, bitmap, 1, 2, bytes + 1, bmi, DIB_RGB_COLORS) != 2 ||
        bytes[0] != 0x7b || bytes[25] != 0x7b || h->biSizeImage != 36)
        return 14;
    for (int y = 0; y < 2; ++y)
        for (int x = 0; x < 9; ++x)
            if (bytes[1 + y * 12 + x] != (BYTE)(expected[6 - y * 3 + x / 3] >> (8 * (x % 3))))
                return 15;
    h->biHeight = 3;
    h->biBitCount = 32;
    out[2] = 0xbadcafe;
    if (GetDIBits(dc, bitmap, 3, 1, out + 1, bmi, 0) ||
        GetDIBits(dc, bitmap, 0, 1, bmi, bmi, 0) ||
        GetDIBits(dc, bitmap, 0, 1, out + 1, bmi, DIB_PAL_COLORS) ||
        GetDIBits(dc, bitmap, 0, 1, (void *)(uintptr_t)-8, bmi, 0) ||
        GetDIBits(NULL, bitmap, 0, 1, out + 1, bmi, 0))
        return 16;
    h->biBitCount = 4;
    if (GetDIBits(dc, bitmap, 0, 1, out + 1, bmi, 0) ||
        GetLastError() != ERROR_NOT_SUPPORTED || out[2] != 0xbadcafe)
        return 17;
    return 0;
}

static struct {
    BITMAPINFOHEADER header;
    DWORD colors[256], guard;
} indexed = {
    .header = {.biSize = sizeof(BITMAPINFOHEADER), .biPlanes = 1, .biBitCount = 8},
    .guard = 0x12345678
};

static int read_indexed(HDC dc, HBITMAP bitmap) {
    BITMAPINFO *info = (BITMAPINFO *)&indexed;
    BITMAPINFOHEADER *h = &indexed.header;
    h->biWidth = h->biHeight = 3;
    h->biClrUsed = 256;
    BYTE bytes[14];
    for (int i = 0; i < 14; ++i)
        bytes[i] = 0x7b;
    indexed.colors[255] = 0xfedcba98;
    h->biCompression = BI_BITFIELDS;
    if (GetDIBits(dc, bitmap, 0, 3, bytes + 1, info, 0) || GetLastError() != ERROR_NOT_SUPPORTED)
        return 31;
    h->biCompression = BI_RGB;
    if (GetDIBits(dc, bitmap, 0, 3, NULL, info, 0) || GetLastError() != ERROR_NOT_SUPPORTED ||
        GetDIBits(dc, bitmap, 0, 0, bytes + 1, info, 0) || GetLastError() != ERROR_NOT_SUPPORTED ||
        GetDIBits(dc, bitmap, 0, 1, indexed.colors + 255, info, 0) ||
        GetLastError() != ERROR_INVALID_PARAMETER || h->biClrUsed != 256 || h->biSizeImage ||
        indexed.colors[255] != 0xfedcba98 || bytes[1] != 0x7b)
        return 32;
    if (GetDIBits(dc, bitmap, 0, 4, bytes + 1, info, 0) != 3 || h->biSizeImage != 12 ||
        h->biClrUsed || indexed.colors[0] || indexed.colors[73] != 0x202040 ||
        indexed.colors[81] != 0x204040 || indexed.colors[155] != 0x606080 ||
        indexed.colors[245] != 0xa0c0c0 || indexed.colors[255] != 0xffffff ||
        indexed.guard != 0x12345678 || bytes[0] != 0x7b || bytes[13] != 0x7b)
        return 33;
    static const BYTE expected[12] = {73, 73, 81, 0, 73, 73, 245, 0, 155, 155, 81, 0};
    for (int i = 0; i < 12; ++i)
        if (bytes[i + 1] != expected[i])
            return 34;
    h->biHeight = -3;
    bytes[9] = 0x7b;
    if (GetDIBits(dc, bitmap, 1, 2, bytes + 1, info, 0) != 2 ||
        bytes[0] != 0x7b || bytes[9] != 0x7b || h->biSizeImage != 12)
        return 35;
    for (int i = 0; i < 8; ++i)
        if (bytes[i + 1] != expected[(i ^ 4) + 4])
            return 36;
    return 0;
}

static int indexed_text(HDC dc) {
    enum { W = 47, H = 24, PITCH = 48 };
    static BYTE pixels[2][PITCH * H];
    HDC screen = GetDC(NULL);
    HBITMAP map = CreateCompatibleBitmap(screen, W, H);
    if (!screen || !map || !ReleaseDC(NULL, screen) || SetBkMode(dc, TRANSPARENT) != OPAQUE ||
        SetTextColor(dc, RGB(255, 0, 0)))
        return 41;
    RECT rect = {2, 1, W, H};
    UINT flags = DT_SINGLELINE | DT_NOPREFIX;
    indexed.header.biWidth = W;
    indexed.header.biHeight = -H;
    for (int i = 0; i < 2; ++i) {
        HGDIOBJ old = SelectObject(dc, map);
        if (!old || !PatBlt(dc, 0, 0, W, H, BLACKNESS))
            return 42;
        int height = i ? DrawTextW(dc, L"M\u20ac", -1, &rect, flags)
                       : DrawTextA(dc, "M\x80!", 2, &rect, flags);
        if (height <= 0 || SelectObject(dc, old) != map ||
            GetDIBits(dc, map, 0, H, pixels[i], (BITMAPINFO *)&indexed, 0) != H ||
            indexed.header.biSizeImage != PITCH * H || indexed.colors[249] != 0xff0000)
            return 43;
    }
    int red = 0, edge = 0;
    for (int y = 0; y < H; ++y) {
        for (int x = 0; x < PITCH; ++x) {
            BYTE color = pixels[0][y * PITCH + x];
            if (color != pixels[1][y * PITCH + x] || (color && (x < 2 || x >= W || y < 1)))
                return 44;
            red += color == 249;
            edge += color && color != 249;
        }
    }
    if (red < 3 || edge < 3 || !DeleteObject(map))
        return 45;
    return 0;
}

static int mono(HDC dc) {
    BYTE bits[4] = {0x80, 0xff, 0x7f, 0x00};
    BITMAP bitmap = {0, 9, 2, 2, 1, 1, bits};
    HBITMAP image = CreateBitmapIndirect(&bitmap);
    if (!image || GetObjectA(image, sizeof(bitmap), &bitmap) != sizeof(bitmap) ||
        bitmap.bmWidthBytes != 2 || bitmap.bmBitsPixel != 1 || bitmap.bmBits)
        return 21;
    struct info info = {.header.biSize = sizeof(BITMAPINFOHEADER)};
    BITMAPINFO *bmi = (BITMAPINFO *)&info;
    DWORD data[3] = {0, 0, 0xdec0de};
    if (GetDIBits(dc, image, 0, 0, NULL, bmi, 0) != 2 || info.header.biSizeImage != 8 ||
        info.header.biBitCount != 1 || GetDIBits(dc, image, 0, 2, data, bmi, 0) != 2 ||
        info.masks[0] || info.masks[1] != 0xffffff || (data[0] & 0x80ff) != 0x7f ||
        (data[1] & 0x80ff) != 0x8080 || data[2] != 0xdec0de)
        return 22;
    indexed.header.biWidth = 9;
    indexed.header.biHeight = -2;
    BYTE mask[24];
    if (GetDIBits(dc, image, 0, 2, mask, (BITMAPINFO *)&indexed, 0) != 2 ||
        indexed.header.biSizeImage != sizeof(mask) || !DeleteObject(image))
        return 25;
    for (int x = 0; x < 12; ++x)
        if (mask[x] != (x == 0 || x == 8 ? 255 : 0) ||
            mask[12 + x] != (x > 0 && x < 8 ? 255 : 0))
            return 26;
    bitmap.bmType = 1;
    if (CreateBitmapIndirect(&bitmap) || CreateBitmap(1, 2, 2, 32, NULL) ||
        CreateBitmap(1, 2, 1, 4, NULL) || CreateBitmap(0x7fffffff, 2, 1, 32, NULL) ||
        CreateBitmap(2, 1, 1, 32, (void *)(uintptr_t)-4))
        return 23;
    HBITMAP empty = CreateBitmap(0, 19, 1, 32, NULL);
    if (!empty || GetObjectW(empty, sizeof(bitmap), &bitmap) != sizeof(bitmap) ||
        bitmap.bmWidth != 1 || bitmap.bmHeight != 1 || bitmap.bmBitsPixel != 1 ||
        !DeleteObject(empty))
        return 24;
    return 0;
}

uint64_t entry(void) {
    HDC dc = CreateCompatibleDC(NULL);
    DWORD pixels[9] = {0, 0, 0x80123456, 0, 0, 0x00aabbcc, 0, 0, 0x00203040};
    HBITMAP bitmap = CreateBitmap(3, 3, 1, 32, pixels);
    BITMAP data;
    if (!dc || !bitmap || GetObjectA(bitmap, 0, NULL) != sizeof(data) ||
        GetObjectA(bitmap, sizeof(data), &data) != sizeof(data) || data.bmWidth != 3 ||
        data.bmHeight != 3 || data.bmBitsPixel != 32 || data.bmWidthBytes != 12 || data.bmBits)
        return 1;
    HGDIOBJ prev = SelectObject(dc, bitmap);
    if (!prev || GetPixel(dc, 2, 0) != RGB(0x12, 0x34, 0x56))
        return 2;
    HBRUSH base = CreateSolidBrush(RGB(0x55, 0x66, 0x77));
    HBRUSH ink = CreateSolidBrush(RGB(0x11, 0x22, 0x33));
    LOGBRUSH lb;
    if (!base || !ink || GetObjectType(base) != OBJ_BRUSH || GetObjectW(ink, sizeof(lb), &lb) != sizeof(lb) ||
        lb.lbColor != RGB(0x11, 0x22, 0x33) || lb.lbStyle != BS_SOLID || lb.lbHatch ||
        GetObjectA(base, 0, NULL) != sizeof(lb) || GetObjectA(base, 8, &lb) != 8 ||
        lb.lbColor != RGB(0x55, 0x66, 0x77))
        return 3;
    HGDIOBJ white = SelectObject(dc, base);
    RECT clip = {-1, 1, 2, 8};
    if (white != GetStockObject(WHITE_BRUSH) || DeleteObject(base) ||
        !PatBlt(dc, -1, -1, 3, 3, PATCOPY) || !FillRect(dc, &clip, ink) ||
        GetCurrentObject(dc, OBJ_BRUSH) != base || !DeleteObject(ink) ||
        FillRect(dc, &clip, ink) || !FillRect(dc, &clip, GetStockObject(NULL_BRUSH)) ||
        SelectObject(dc, white) != base || !DeleteObject(base) || SelectObject(dc, prev) != bitmap)
        return 4;
    int result = read_color(dc, bitmap);
    if (result) return result;
    result = read_indexed(dc, bitmap);
    if (result) return result;
    if (!DeleteObject(bitmap) || GetObjectA(bitmap, 0, NULL)) return 5;
    result = indexed_text(dc);
    if (result) return result;
    result = mono(dc);
    if (result) return result;
    RECT single = {0, 0, 1, 1};
    if (GetSysColor(COLOR_WINDOW) != 0xffffff || !FillRect(dc, &single, (HBRUSH)(COLOR_WINDOW + 1)) ||
        GetPixel(dc, 0, 0) != 0xffffff || !FillRect(dc, &single, GetSysColorBrush(COLOR_WINDOWTEXT)) ||
        GetPixel(dc, 0, 0) || GetSysColorBrush(31) || !FillRect(dc, &single, white) ||
        SetDCBrushColor(dc, 0) != 0xffffff ||
        GetDCBrushColor(dc) || !FillRect(dc, &single, GetStockObject(DC_BRUSH)) ||
        GetPixel(dc, 0, 0) || SetDCBrushColor(dc, 0xffffff) ||
        GetDCBrushColor(dc) != 0xffffff || !FillRect(dc, &single, GetStockObject(DC_BRUSH)) ||
        GetPixel(dc, 0, 0) != 0xffffff || FillRect(dc, &single, GetStockObject(GRAY_BRUSH)) ||
        GetLastError() != ERROR_NOT_SUPPORTED || GetPixel(dc, 0, 0) != 0xffffff || !DeleteDC(dc))
        return 6;
    LOGFONTW source = {.lfHeight = -18, .lfFaceName = L"Árbol €"};
    LOGFONTA name;
    HFONT font = CreateFontIndirectW(&source);
    if (!font || GetObjectA(font, 0, NULL) != sizeof(name) ||
        GetObjectA(font, sizeof(name), &name) != sizeof(name) ||
        name.lfHeight != -18 || (BYTE)name.lfFaceName[0] != 0xc1 ||
        (BYTE)name.lfFaceName[6] != 0x80 || name.lfFaceName[7] || !DeleteObject(font))
        return 7;
    return 0x47444932;
}
