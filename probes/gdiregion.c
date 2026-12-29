#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

struct region_data {
    RGNDATAHEADER header;
    RECT rect[4];
    DWORD guard;
};

_Static_assert(sizeof(RGNDATAHEADER) == 32 && sizeof(RECT) == 16, "GDI region layout");

static int rect_eq(RECT r, int l, int t, int x, int y) {
    return r.left == l && r.right == x && r.top == t && r.bottom == y;
}

static int pixels(HRGN region) {
    HDC dc = CreateCompatibleDC(NULL);
    HBITMAP bitmap = CreateBitmap(7, 6, 1, 32, NULL);
    HBRUSH first = CreateSolidBrush(RGB(17,34,51)), second = CreateSolidBrush(RGB(12,23,34));
    HGDIOBJ old = SelectObject(dc, bitmap), brush = SelectObject(dc, second);
    if (!dc || !bitmap || !first || !second || !old || !brush ||
        !PatBlt(dc, 0, 0, 7, 6, BLACKNESS))
        return 40;
    for (unsigned pass = 0; pass < 3; ++pass) {
        if (!(pass == 0 ? FillRgn(dc, region, first) :
              pass == 1 ? PaintRgn(dc, region) : InvertRgn(dc, region)))
            return 41 + pass;
        if (GetCurrentObject(dc, OBJ_BRUSH) != second)
            return 44;
        COLORREF color = pass ? RGB(12,23,34) : RGB(17,34,51);
        if (pass == 2)
            color ^= 0xffffff;
        for (int y = 0; y < 6; y++)
            for (int x = 0; x < 7; x++) {
                int hit = x < 6 && y < 5 && !(x >= 1 && x < 4 && y >= 2 && y < 4);
                if (GetPixel(dc,x,y) != (hit ? color : 0))
                    return 45 + pass;
            }
    }
    if (FillRgn(dc, region, (HBRUSH)bitmap) || InvertRgn(NULL, region) ||
        GetPixel(dc,0,0) != (RGB(12,23,34) ^ 0xffffff))
        return 48;
    if (SelectObject(dc, old) != bitmap || SelectObject(dc, brush) != second ||
        !DeleteObject(first) || !DeleteObject(second) || !DeleteObject(bitmap) || !DeleteDC(dc))
        return 49;
    return 0;
}

uint64_t entry(void) {
    RECT inverted = {6,5,-2,-1}, box;
    HRGN a = CreateRectRgnIndirect(&inverted), b = CreateRectRgn(1,2,4,4);
    HRGN dest = CreateRectRgn(9,1,9,8);
    if (!a || !b || !dest || GetObjectType(a) != OBJ_REGION ||
        GetRgnBox(a, &box) != SIMPLEREGION || !rect_eq(box,-2,-1,6,5) ||
        GetRgnBox(dest,&box) != NULLREGION || !rect_eq(box,0,0,0,0))
        return 1;
    if (!SetRectRgn(b,4,4,1,2) || !PtInRegion(b,1,2) || PtInRegion(b,4,3) ||
        PtInRegion(b,3,4) || !PtInRegion(a,-2,-1))
        return 2;
    for (int op = RGN_AND; op <= RGN_COPY; ++op) {
        int complex = op == RGN_XOR || op == RGN_DIFF;
        if (CombineRgn(dest,a,op == RGN_COPY ? NULL : b,op) != (complex ? COMPLEXREGION : SIMPLEREGION))
            return 3;
        for (int y = -2; y <= 5; ++y)
            for (int x = -3; x <= 6; ++x) {
                int outer = x >= -2 && x < 6 && y >= -1 && y < 5;
                int inner = x >= 1 && x < 4 && y >= 2 && y < 4;
                int expected = op == RGN_AND ? inner : complex ? outer && !inner : outer;
                if (!!PtInRegion(dest,x,y) != expected)
                    return 4 + op;
            }
    }
    if (!EqualRgn(dest,a) || CombineRgn(dest,dest,b,RGN_DIFF) != COMPLEXREGION ||
        EqualRgn(dest,a) || GetRgnBox(dest,&box) != COMPLEXREGION || !rect_eq(box,-2,-1,6,5))
        return 10;
    RECT hole = {1,2,4,4}, touch = {6,4,7,5}, reversed = {2,3,0,1};
    if (RectInRegion(dest,&hole) || RectInRegion(dest,&touch) || !RectInRegion(dest,&reversed))
        return 11;
    struct region_data r = {.header.dwSize=123, .guard=0x76543210};
    DWORD size = GetRegionData(dest,0,NULL);
    if (size != 96 || GetRegionData(dest,95,(RGNDATA *)&r) || r.header.dwSize != 123 ||
        GetRegionData(dest,sizeof(r),(RGNDATA *)&r) != size || r.guard != 0x76543210 ||
        r.header.dwSize != 32 || r.header.iType != RDH_RECTANGLES || r.header.nCount != 4 ||
        r.header.nRgnSize != 64 || !rect_eq(r.header.rcBound,-2,-1,6,5) ||
        !rect_eq(r.rect[0],-2,-1,6,2) || !rect_eq(r.rect[1],-2,2,1,4) ||
        !rect_eq(r.rect[2],4,2,6,4) || !rect_eq(r.rect[3],-2,4,6,5))
        return 12;
    HRGN copy = ExtCreateRegion(NULL,size,(RGNDATA *)&r);
    if (!copy || !EqualRgn(copy,dest) || OffsetRgn(copy,7,-10) != COMPLEXREGION ||
        GetRgnBox(copy,&box) != COMPLEXREGION || !rect_eq(box,5,-11,13,-5) ||
        !PtInRegion(copy,5,-11) || PtInRegion(copy,8,-8) ||
        OffsetRgn(copy,-7,10) != COMPLEXREGION || !EqualRgn(dest,copy))
        return 13;
    if (CombineRgn(dest,a,NULL,RGN_DIFF) || CombineRgn(dest,a,b,19) ||
        CombineRgn(NULL,a,b,RGN_OR) || !EqualRgn(dest,copy) ||
        GetRgnBox(copy,(RECT *)(uintptr_t)-8) || CreateRectRgnIndirect(NULL) ||
        ExtCreateRegion(NULL,95,(RGNDATA *)&r))
        return 14;
    if (OffsetRgn(copy,INT32_MAX,-1) != ERROR || !EqualRgn(copy,dest))
        return 18;
    XFORM transform = {1,0,0,1,0,0};
    r.rect[0] = (RECT){1,-1,6,5};
    r.rect[1] = (RECT){-2,-1,3,5};
    r.rect[2] = (RECT){-3,-1,-3,4};
    r.rect[3] = (RECT){0,1,1,2};
    HRGN joined = ExtCreateRegion(&transform,size,(RGNDATA *)&r);
    if (!joined || !EqualRgn(joined,a) || !DeleteObject(joined))
        return 19;
    transform.eM12 = 2;
    if (ExtCreateRegion(&transform,size,(RGNDATA *)&r))
        return 20;
    r.header.nCount = 0xffffffff;
    if (ExtCreateRegion(NULL,sizeof(r),(RGNDATA *)&r))
        return 15;
    int result = pixels(dest);
    if (result)
        return result;
    if (CombineRgn(b,dest,b,RGN_OR) != SIMPLEREGION || !EqualRgn(b,a) ||
        CombineRgn(b,b,b,RGN_XOR) != NULLREGION ||
        OffsetRgn(b,-3,5) != NULLREGION || GetRgnBox(b,&box) != NULLREGION ||
        !rect_eq(box,0,0,0,0) || GetRegionData(b,0,NULL) != 32)
        return 16;
    if (!DeleteObject(copy) || DeleteObject(copy) || GetObjectType(copy) ||
        GetRgnBox(copy,&box) || PtInRegion(copy,0,0) || !DeleteObject(a) ||
        !DeleteObject(b) || !DeleteObject(dest))
        return 17;
    return 0x47444934;
}
