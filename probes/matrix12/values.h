// What a texel holds and what a value must be: the layout of a format from its name, the pattern that fills every
// resource, the way from bits to numbers and back, and the only place that compares. There is no Direct3D in here,
// tools/tests/matrix12.c compiles it alone.
//
// The rules are those of the Direct3D 11.3 Functional Specification: 3.2.3 for the conversions, 19.4 for the formats
// whose texels share a component, 19.5 for the blocks.
enum { NOTHING, UNORM, SNORM, FLOATS, UINTS, SINTS };                       // of a component
enum { PLAIN, SHARED, PAIRS, BC1, BC2, BC3, BC4, BC5, BC6, BC7, VIDEO };   // of a format

typedef struct {
    const char *name;
    UINT id, parent, code, srgb, planes;
    UINT bytes, wide, high;                         // of a texel, or of a block of wide x high of them
    struct { UINT kind, bits, at; } part[4];        // red (or depth), green (or stencil), blue, alpha
} Format;
typedef union { UINT u[4]; int i[4]; float f[4]; } Value;

// Of the first component that it has.
static inline UINT kind_of(const Format *f) { return f->part[f->part[0].kind ? 0 : f->part[1].kind ? 1 : 3].kind; }
static inline int integer(const Format *f) { return kind_of(f) == UINTS || kind_of(f) == SINTS; }
static inline float magnitude(float x) { return x < 0 ? -x : x; }

// ---- Names

static inline int starts(const char *text, const char *with) {
    while (*with)
        if (*text++ != *with++)
            return 0;
    return 1;
}
static inline int ends(const char *text, const char *with) {
    UINT a = 0, b = 0;
    while (text[a]) ++a;
    while (with[b]) ++b;
    return a >= b && starts(text + a - b, with);
}

// R24_UNORM_X8_TYPELESS: letters with their bits, from the lowest one on, and after them what they are.
static inline int read_format(Format *f, UINT id, const char *name, UINT parent) {
    static const struct { const char *name; UINT code, bytes, wide, high, planes; } odd[] = {
        {"R8G8_B8G8", PAIRS, 4, 2, 1, 1}, {"G8R8_G8B8", PAIRS, 4, 2, 1, 1}, {"BC1_", BC1, 8, 4, 4, 1},
        {"BC2_", BC2, 16, 4, 4, 1}, {"BC3_", BC3, 16, 4, 4, 1}, {"BC4_", BC4, 8, 4, 4, 1}, {"BC5_", BC5, 16, 4, 4, 1},
        {"BC6H_", BC6, 16, 4, 4, 1}, {"BC7_", BC7, 16, 4, 4, 1}, {"AYUV", VIDEO, 4, 1, 1, 1}, {"Y410", VIDEO, 4, 1, 1, 1},
        {"Y416", VIDEO, 8, 1, 1, 1}, {"NV12", VIDEO, 1, 1, 1, 2}, {"P010", VIDEO, 2, 1, 1, 2}, {"P016", VIDEO, 2, 1, 1, 2},
        {"P208", VIDEO, 1, 1, 1, 2}, {"YUY2", VIDEO, 4, 2, 1, 1}, {"Y210", VIDEO, 8, 2, 1, 1}, {"Y216", VIDEO, 8, 2, 1, 1}};
    static const struct { const char *name; UINT kind; } kinds[] = {
        {"UNORM", UNORM}, {"SNORM", SNORM}, {"FLOAT", FLOATS}, {"UINT", UINTS}, {"SINT", SINTS}, {"TYPELESS", NOTHING},
        {"SHAREDEXP", FLOATS}, {"SRGB", UNORM}, {"XR", UNORM}, {"BIAS", UNORM}};
    *f = (Format){.name = name, .id = id, .parent = parent, .wide = 1, .high = 1, .planes = 1, .srgb = ends(name, "_SRGB")};
    for (UINT i = 0; i < sizeof(odd) / sizeof(*odd); ++i) {
        if (!starts(name, odd[i].name))
            continue;
        f->code = odd[i].code, f->bytes = odd[i].bytes, f->wide = odd[i].wide, f->high = odd[i].high;
        f->planes = odd[i].planes;
        const UINT parts = f->code == VIDEO || ends(name, "TYPELESS") ? 0 : f->code == BC4 ? 1 : f->code == BC5 ? 2 :
                           f->code == PAIRS || f->code == BC6 ? 3 : 4;
        for (UINT c = 0; c < parts; ++c)
            f->part[c].kind = f->code == BC6 ? FLOATS : ends(name, "SNORM") ? SNORM : UNORM;
        return 1;
    }
    f->code = starts(name, "R9G9B9E5") ? SHARED : PLAIN;
    UINT at = 0, open = 0;                          // the first bit of the next letter, and the letters without a kind
    for (const char *s = name; *s;) {
        UINT i = 0;
        for (; i < sizeof(kinds) / sizeof(*kinds) && !starts(s, kinds[i].name); ++i)
            ;
        if (i < sizeof(kinds) / sizeof(*kinds)) {
            for (UINT c = 0; c < 4; ++c)
                if (open >> c & 1)
                    f->part[c].kind = kinds[i].kind;
            open = 0;
            while (*s && *s++ != '_')
                ;
            continue;
        }
        const char letter = *s++;
        UINT bits = 0;
        for (; *s >= '0' && *s <= '9'; ++s)
            bits = 10 * bits + (UINT)(*s - '0');
        const UINT c = letter == 'R' || letter == 'D' ? 0 : letter == 'G' || letter == 'S' ? 1 : letter == 'B' ? 2 :
                       letter == 'A' ? 3 : 4;
        if (!bits || (c == 4 && letter != 'X' && letter != 'E'))
            return 0;
        if (c < 4)
            f->part[c].bits = bits, f->part[c].at = at, open |= 1u << c;
        at += bits;
        s += *s == '_';
    }
    f->bytes = at / 8;
    f->planes = starts(name, "D24") || starts(name, "R24") || starts(name, "X24") || starts(name, "D32_FLOAT_S8") ||
                starts(name, "R32G8X24") || starts(name, "R32_FLOAT_X8") || starts(name, "X32") ? 2 : 1;
    return at && at % 8 == 0 && at <= 128;
}

// ---- Bits

static inline UINT ones(UINT bits) { return bits > 31 ? ~0u : (1u << bits) - 1; }
static inline void put(UINT raw[4], UINT at, UINT bits, UINT value) {       // 32 bits at most, over two words
    const UINT word = at / 32, from = at % 32;
    const unsigned long long mask = (unsigned long long)ones(bits) << from, v = (unsigned long long)value << from & mask;
    raw[word] = (raw[word] & ~(UINT)mask) | (UINT)v;
    if (mask >> 32)
        raw[word + 1] = (raw[word + 1] & ~(UINT)(mask >> 32)) | (UINT)(v >> 32);
}
static inline UINT get(const UINT raw[4], UINT at, UINT bits) {
    const UINT word = at / 32, from = at % 32;
    const unsigned long long v = raw[word] | (from + bits > 32 ? (unsigned long long)raw[word + 1] << 32 : 0);
    return (UINT)(v >> from) & ones(bits);
}

// The numbers of 10, 11 and 16 bits have five bits of exponent. To the nearest one, to the even one in a tie.
static inline UINT pack_float(float value, UINT mantissa, int sign) {
    const Value v = {.f = {value}};
    const UINT bits = v.u[0] & 0x7fffffff, minus = v.u[0] >> 31;
    if (minus && !sign)
        return 0;
    const UINT high = sign ? minus << (mantissa + 5) : 0;
    if (bits >= 0x7f800000)
        return high | 31u << mantissa | (bits > 0x7f800000);
    const int e = (int)(bits >> 23) - 112;
    const UINT m = (bits & 0x7fffff) | 0x800000, drop = 23 - mantissa + (e < 1 ? (UINT)(1 - e) : 0);
    if (drop > 24)
        return high;
    UINT kept = m >> drop;
    const UINT rest = m & ones(drop), half = 1u << (drop - 1);
    kept += rest > half || (rest == half && kept & 1);
    if (e >= 1)
        kept += (UINT)(e - 1) << mantissa;          // The leading one of `kept` is the last step of the exponent.
    return high | (kept < 31u << mantissa ? kept : 31u << mantissa);
}
static inline float unpack_float(UINT bits, UINT mantissa) {
    const UINT e = bits >> mantissa & 31, m = bits & ones(mantissa), minus = bits >> (mantissa + 5) & 1;
    Value v = {.u = {(e == 31 ? 255 : e + 112) << 23 | m << (23 - mantissa)}};
    if (!e)
        v.f[0] = (float)m / (float)(1u << (14 + mantissa));
    return minus ? -v.f[0] : v.f[0];
}

static inline double root(double x, UINT n) {       // of a number from 0 to 1
    if (!(x > 0))
        return 0;
    for (double r = 1;;) {                          // Newton comes down from above, until rounding stops it.
        double p = 1;
        for (UINT k = 1; k < n; ++k)
            p *= r;
        const double next = ((n - 1) * r + x / p) / n;
        if (next >= r)
            return r;
        r = next;
    }
}
static inline double to_linear(double s) {
    const double x = (s + .055) / 1.055, r = root(x, 5);
    return s <= .04045 ? s / 12.92 : x * x * r * r;                 // x to the 2.4
}
static inline double to_srgb(double l) {
    const double r = root(l, 12);
    return l <= .0031308 ? 12.92 * l : 1.055 * r * r * r * r * r - .055;    // l to the 1 / 2.4
}

// ---- One component, as a shader sees it

static inline float part_value(const Format *f, UINT c, UINT bits) {
    const UINT n = f->part[c].bits;
    const Value v = {.u = {bits}};
    double x;
    switch (f->part[c].kind) {
    case UNORM:
        x = (double)bits / ones(n);
        return (float)(f->srgb && c < 3 ? to_linear(x) : x);
    case SNORM:
        x = (double)((int)(bits << (32 - n)) >> (32 - n)) / ones(n - 1);
        return (float)(x < -1 ? -1 : x);
    case FLOATS:
        return n == 32 ? v.f[0] : unpack_float(bits, n == 16 ? 10 : n - 5);
    }
    return 0;
}
static inline UINT part_bits(const Format *f, UINT c, float value) {        // the nearest
    const UINT n = f->part[c].bits;
    const Value v = {.f = {value}};
    double x = value;
    switch (f->part[c].kind) {
    case UNORM:
        x = !(x > 0) ? 0 : x > 1 ? 1 : x;
        return (UINT)((f->srgb && c < 3 ? to_srgb(x) : x) * ones(n) + .5);
    case SNORM:
        x = (x != x ? 0 : x < -1 ? -1 : x > 1 ? 1 : x) * ones(n - 1);
        return (UINT)(int)(x < 0 ? x - .5 : x + .5) & ones(n);
    case FLOATS:
        return n == 32 ? v.u[0] : pack_float(value, n == 16 ? 10 : n - 5, n == 16);
    }
    return 0;
}
// How far the next number of the format is.
static inline float unit(const Format *f, UINT c, float value) {
    if (f->part[c].kind != UNORM && f->part[c].kind != SNORM && f->part[c].kind != FLOATS)
        return 0;
    const float x = f->part[c].kind == FLOATS ? magnitude(value) : value;
    const UINT here = part_bits(f, c, x), mask = ones(f->part[c].bits);
    const float mid = part_value(f, c, here), up = part_value(f, c, (here + 1) & mask), low = part_value(f, c, (here - 1) & mask);
    const float a = here == mask ? 0 : up - mid, b = !here ? 0 : mid - low;  // A SNORM of 0 or -1 has its other neighbor.
    return magnitude(a) > 1 && f->part[c].kind != FLOATS ? magnitude(b) : magnitude(b) > 1 && f->part[c].kind != FLOATS ?
           magnitude(a) : a > b ? a : b;
}

// ---- One texel of a format without blocks

// The numbers that a shader gets. A component that the format does not have is 0, or 1 when it is alpha.
static inline void decode(const Format *f, const UINT raw[4], UINT x, Value *v) {
    const int whole = integer(f);
    *v = (Value){{0, 0, 0, whole ? 1 : 0x3f800000}};
    if (f->code == SHARED) {
        const int e = (int)get(raw, 27, 5) - 24;                    // 9 bits of mantissa, a bias of 15
        for (UINT c = 0; c < 3; ++c)
            v->f[c] = (float)(e < 0 ? get(raw, 9 * c, 9) / (double)(1u << -e) : get(raw, 9 * c, 9) * (double)(1u << e));
        return;
    }
    if (f->code == PAIRS) {                                         // R G B G or G R G B, one green for each texel
        const UINT first = starts(f->name, "G8");
        v->f[0] = get(raw, 8 * first, 8) / 255.f;
        v->f[1] = get(raw, 8 * (2 * (x & 1) + !first), 8) / 255.f;
        v->f[2] = get(raw, 8 * (2 + first), 8) / 255.f;
        return;
    }
    for (UINT c = 0; c < 4; ++c) {
        const UINT n = f->part[c].bits;
        if (!f->part[c].kind)
            continue;
        const UINT bits = get(raw, f->part[c].at, n);
        if (whole || f->part[c].kind == UINTS)
            v->u[c] = f->part[c].kind == SINTS && n < 32 ? (UINT)((int)(bits << (32 - n)) >> (32 - n)) : bits;
        else
            v->f[c] = part_value(f, c, bits);
    }
}
// What a target, a clear or a store of these numbers leaves. Whole numbers keep their low bits.
static inline void encode(const Format *f, const Value *v, UINT raw[4]) {
    raw[0] = raw[1] = raw[2] = raw[3] = 0;
    for (UINT c = 0; c < 4; ++c)
        if (f->part[c].kind)
            put(raw, f->part[c].at, f->part[c].bits,
                f->part[c].kind == UINTS || f->part[c].kind == SINTS ? v->u[c] : part_bits(f, c, v->f[c]));
}
// The bits that count: the X of B8G8R8X8 and the byte beside 24 bits of depth hold anything.
static inline void mask_of(const Format *f, UINT mask[4]) {
    UINT any = 0;
    mask[0] = mask[1] = mask[2] = mask[3] = 0;
    for (UINT c = 0; f->code == PLAIN && c < 4; ++c)
        if (f->part[c].kind)
            put(mask, f->part[c].at, f->part[c].bits, ~0u), any = 1;
    for (UINT i = 0; !any && i < f->bytes; ++i)
        put(mask, 8 * i, 8, 255);
}

// ---- The pattern

// Every place, level and slice has its own bits, so that a wrong one always shows. z is the slice, the face or the depth.
static inline UINT noise(UINT x, UINT y, UINT z, UINT level) {
    UINT h = x * 0x9e3779b1u ^ y * 0x85ebca77u ^ z * 0xc2b2ae3du ^ level * 0x27d4eb2fu;
    h ^= h >> 15, h *= 0x2c1b3c6du;
    return h ^ h >> 13;
}
static inline UINT more_noise(UINT h, UINT c) {     // another one for each component
    h = (h ^ c * 0x9e3779b9u) * 0x85ebca6bu;
    return h ^ h >> 15;
}
static inline float some_float(UINT h, int sign) {  // All formats of floats hold them.
    static const float numbers[8] = {0, .25f, .5f, 1, 2, 100, -1, -.5f};
    return numbers[sign ? h & 7 : h % 6];
}

// A block has two ends, and each texel takes one of them as it is, by a bit of `takes`.
typedef struct { UINT end[2][4], takes; } Block;
static inline Block block_of(const Format *f, UINT x, UINT y, UINT z, UINT level) {
    const UINT h = noise(x / 4, y / 4, z, level + 16);
    Block b = {.takes = more_noise(h, 9) & 0xffff};
    if (f->code == BC6 || f->code == BC7)
        b.takes &= ~1u;                             // The first index has one bit less, which is zero.
    for (UINT i = 0; i < 2; ++i)
        for (UINT c = 0; c < 4; ++c) {
            const UINT bits = f->code == BC6 ? 10 : f->code == BC7 || f->code >= BC4 || (f->code == BC3 && c == 3) ? 8 :
                              f->code == BC2 && c == 3 ? 4 : c == 1 ? 6 : 5;
            b.end[i][c] = more_noise(h, 4 * i + c) & ones(bits);
            if (f->part[0].kind == SNORM && b.end[i][c] == 128)
                b.end[i][c] = 129;                  // Two patterns mean -1.
            if (f->code == BC7)                     // The lowest bit of an end is one for all its components.
                b.end[i][c] = (b.end[i][c] & 254) | (h >> i & 1);
        }
    return b;
}
static inline void block_bits(const Format *f, const Block *b, UINT raw[4]) {
    const UINT color = f->code == BC1 ? 0 : 64;
    raw[0] = raw[1] = raw[2] = raw[3] = 0;
    if (f->code <= BC3) {
        for (UINT i = 0; i < 2; ++i) {
            put(raw, color + 16 * i, 5, b->end[i][2]);
            put(raw, color + 16 * i + 5, 6, b->end[i][1]);
            put(raw, color + 16 * i + 11, 5, b->end[i][0]);
        }
        for (UINT t = 0; t < 16; ++t)
            put(raw, color + 32 + 2 * t, 2, b->takes >> t & 1);
        for (UINT t = 0; f->code == BC2 && t < 16; ++t)
            put(raw, 4 * t, 4, b->end[b->takes >> t & 1][3]);
    }
    if (f->code >= BC3 && f->code <= BC5)           // One block of a single component for alpha, or for red and for green.
        for (UINT half = 0; half < (f->code == BC5 ? 2 : 1); ++half) {
            const UINT c = f->code == BC3 ? 3 : half;
            put(raw, 64 * half, 8, b->end[0][c]);
            put(raw, 64 * half + 8, 8, b->end[1][c]);
            for (UINT t = 0; t < 16; ++t)
                put(raw, 64 * half + 16 + 3 * t, 3, b->takes >> t & 1);
        }
    if (f->code == BC6) {                           // Mode 11: both ends with ten bits, no difference.
        put(raw, 0, 5, 3);
        for (UINT i = 0; i < 2; ++i)
            for (UINT c = 0; c < 3; ++c)
                put(raw, 5 + 30 * i + 10 * c, 10, b->end[i][c]);
    }
    if (f->code == BC7) {                           // Mode 6: one pair of ends with seven bits and their lowest one.
        put(raw, 6, 1, 1);
        for (UINT c = 0; c < 4; ++c)
            for (UINT i = 0; i < 2; ++i)
                put(raw, 7 + 14 * c + 7 * i, 7, b->end[i][c] >> 1);
        put(raw, 63, 1, b->end[0][0] & 1);
        put(raw, 64, 1, b->end[1][0] & 1);
    }
    if (f->code >= BC6)
        for (UINT t = 1; t < 16; ++t)
            put(raw, 64 + 4 * t, 4, b->takes >> t & 1 ? 15 : 0);
}
static inline float end_value(const Format *f, const Block *b, UINT i, UINT c) {
    const UINT v = b->end[i][c];
    if (f->code == BC6) {                           // 19.5.13.5 and 19.5.13.6, and the result is the bits of a half.
        if (f->part[0].kind == FLOATS && ends(f->name, "UF16"))
            return unpack_float((!v ? 0 : v == 1023 ? 0xffff : ((v << 16) + 0x8000) >> 10) * 31 >> 6, 10);
        const UINT minus = v >> 9, m = minus ? 1024 - v : v;
        return unpack_float((!m ? 0 : m >= 511 ? 0x7fff : ((m << 15) + 0x4000) >> 9) * 31 >> 5 | (m ? minus << 15 : 0), 10);
    }
    if (f->part[0].kind == SNORM)
        return (float)((int)(v << 24) >> 24) / 127;
    const double x = f->code >= BC4 || (f->code == BC3 && c == 3) ? v / 255. : f->code == BC2 && c == 3 ? v / 15. :
                     c == 3 ? 1 : c == 1 ? v / 63. : v / 31.;
    return (float)x;
}
static inline float block_value(const Format *f, UINT c, float x) {
    return f->srgb && c < 3 ? (float)to_linear(x < 0 ? 0 : x > 1 ? 1 : x) : x;
}

// The bits of the texel at x, y, or of the block that has it.
static inline void pattern(const Format *f, UINT x, UINT y, UINT z, UINT level, UINT raw[4]) {
    if (f->code >= BC1 && f->code <= BC7) {
        const Block b = block_of(f, x, y, z, level);
        block_bits(f, &b, raw);
        return;
    }
    const UINT h = noise(x / f->wide, y / f->high, z, level);
    for (UINT i = 0; i < 4; ++i)
        raw[i] = i < (f->bytes + 3) / 4 ? more_noise(h, i) : 0;
    if (f->bytes < 4)
        raw[0] &= ones(8 * f->bytes);
    if (f->code == SHARED) {                        // The smallest exponent that holds the largest number, as encoders do it:
        float n[3], most = 0;                       // a copy may give another one for the same numbers.
        for (UINT c = 0; c < 3; ++c)
            n[c] = some_float(more_noise(h, c), 0), most = n[c] > most ? n[c] : most;
        UINT e = 0;
        while (most > 0 && most * (float)(1u << 24) >= 512 * (float)(1u << e))
            ++e;
        raw[0] = e << 27;
        for (UINT c = 0; c < 3; ++c)
            put(raw, 9 * c, 9, (UINT)(n[c] * (float)(1u << 24) / (float)(1u << e)));
    }
    if (f->code == PLAIN && (f->id == 40 || (f->planes > 1 && f->bytes == 8))) {
        const Value depth = {.f = {(float)(more_noise(h, 0) & 1023) / 1024}};
        raw[0] = depth.u[0];                        // A depth is from 0 to 1, whatever else the format has.
        return;
    }
    for (UINT c = 0; f->code == PLAIN && c < 4; ++c) {
        const UINT n = f->part[c].bits, some = more_noise(h, c);
        if (f->part[c].kind == FLOATS)
            put(raw, f->part[c].at, n, part_bits(f, c, some_float(some, n > 11)));
        else if (f->part[c].kind == SNORM && get(raw, f->part[c].at, n) == 1u << (n - 1))
            put(raw, f->part[c].at, n, (1u << (n - 1)) + 1);        // Two patterns mean -1.
    }
}
// What a shader gets from that texel, and how far the answer may be from it.
static inline void texel(const Format *f, UINT x, UINT y, UINT z, UINT level, Value *v, float slack[4]) {
    slack[0] = slack[1] = slack[2] = slack[3] = 0;
    if (f->code >= BC1 && f->code <= BC7) {
        const Block b = block_of(f, x, y, z, level);
        const UINT i = b.takes >> (x % 4 + 4 * (y % 4)) & 1;
        *v = (Value){{0, 0, 0, 0x3f800000}};
        for (UINT c = 0; c < 4; ++c) {
            if (!f->part[c].kind)
                continue;
            const float x = end_value(f, &b, i, c);
            v->f[c] = block_value(f, c, x);
            if (f->code == BC6) {
                slack[c] = magnitude(x) / 4096;
                continue;
            }
            // 19.5.2 lets the first three be near, before sRGB becomes linear. The rest is exact.
            const float away = f->code <= BC3 ? 1 / 255.f + .03f * magnitude(end_value(f, &b, 1, c) - end_value(f, &b, 0, c)) :
                               f->srgb ? .5f / 255 : 1 / 1024.f;
            const float up = block_value(f, c, x + away) - v->f[c], low = v->f[c] - block_value(f, c, x - away);
            slack[c] = up > low ? up : low;
        }
        return;
    }
    UINT raw[4];
    pattern(f, x, y, z, level, raw);
    decode(f, raw, x, v);
    if (integer(f))
        return;
    for (UINT c = 0; c < 4; ++c)
        slack[c] = f->code == SHARED ? .5f * (float)(1u << (raw[0] >> 27)) / (1u << 24) : f->code == PAIRS ? .5f / 255 : !f->part[c].kind || f->part[c].kind == UINTS ? 0 :
                   // Half a step: the same bits when it is encoded again.
                   unit(f, c, v->f[c]) * (f->srgb && c < 3 ? 1 : f->part[c].kind == UNORM && (f->planes > 1 || f->name[0] == 'D') ?
                                          1 : .5f);
}
// D3D12_SHADER_COMPONENT_MAPPING: three bits for each component, 4 is a zero and 5 a one.
static inline void mapped(UINT map, int whole, Value *v) {
    const Value from = *v;
    for (UINT c = 0; c < 4; ++c) {
        const UINT m = map >> 3 * c & 7;
        v->u[c] = m < 4 ? from.u[m] : m == 4 ? 0 : whole ? 1 : 0x3f800000;
    }
}

// ---- The only place that compares

static UINT spoil;                                  // 0, or which value of every check is wrong on purpose
static void say(const char *text, ...);

typedef struct { UINT cell; const char *step; UINT total, seen, bad; char first[400]; } Check;

static inline int spoils(const Check *k) { return spoil && k->seen == (spoil - 1) % k->total; }
static inline void count(Check *k, int good, const UINT at[5], const UINT *got, const UINT *want, UINT words) {
    ++k->seen;
    if (good || k->bad++)
        return;
    static const char digits[] = "0123456789abcdef";
    char *s = k->first;
    const UINT *const lists[3] = {at, got, want};
    static const char *const names[3] = {"at=", " got=", " want="};
    for (UINT n = 0; n < 3; ++n) {
        for (const char *t = names[n]; *t; ++t)
            *s++ = *t;
        for (UINT i = 0; i < (n ? words : 5); ++i) {
            UINT value = lists[n][i], base = n ? 16 : 10, size = 1;
            if (i)
                *s++ = n ? ':' : ',';
            for (UINT v = value; v >= base; v /= base)
                ++size;
            for (UINT d = size; d--; value /= base)
                s[d] = digits[value % base];
            s += size;
        }
    }
    *s = 0;
}
// The same bits, where the mask has ones. No mask is all of them. At most 8 words.
static inline void same(Check *k, const UINT at[5], const UINT *got, const UINT *want, const UINT *mask, UINT words) {
    UINT is[8], must[8];
    int good = 1;
    UINT turn = spoils(k);
    for (UINT i = 0; i < words; ++i) {
        const UINT m = mask ? mask[i] : ~0u;
        is[i] = got[i] & m, must[i] = want[i] & m;
        if (turn && m)
            must[i] ^= m & (0u - m), turn = 0;
        good &= is[i] == must[i];
    }
    count(k, good, at, is, must, words);
}
// A number of the format as a step of its scale: neighbors differ by one.
static inline long long step_of(UINT kind, UINT n, UINT bits) {
    const UINT sign = 1u << (n - 1);
    if (kind == SNORM && bits == sign)
        ++bits;                                     // Two patterns mean -1.
    if (kind == FLOATS && n >= 16)
        return bits & sign ? -(long long)(bits ^ sign) : bits;
    return kind == SNORM && bits & sign ? (long long)bits - 2 * (long long)sign : bits;
}
// The bits of a texel that the device made out of numbers, for each component at most `steps` away. Whole numbers, floats of
// 32 bits and the smallest components have nothing to round. The journal has the bits of each component.
static inline void nearly(Check *k, const UINT at[5], const Format *f, const UINT got[4], const UINT want[4], UINT steps) {
    UINT is[4] = {0}, must[4] = {0}, turn = spoils(k);
    int good = 1;
    for (UINT c = 0; c < 4; ++c) {
        const UINT n = f->part[c].bits, kind = f->part[c].kind;
        if (!kind)
            continue;
        is[c] = get(got, f->part[c].at, n), must[c] = get(want, f->part[c].at, n);
        if (turn)
            must[c] ^= 1u << (n - 2), turn = 0;
        const long long away = step_of(kind, n, is[c]) - step_of(kind, n, must[c]);
        const long long may = kind == UINTS || kind == SINTS || n < 5 || n == 32 ? 0 : steps;
        good &= away <= may && -away <= may;
    }
    count(k, good, at, is, must, 4);
}
// The bits of a texel that a target made out of numbers. A number between two steps of the format may go to either of them,
// if that one is at most `steps` away: 3.2.3.6 lets a conversion be .6 off, and blending has the precision of the format.
// Small floats may round toward zero, which is a whole step. With no steps they have to be exact.
static inline void lands(Check *k, const UINT at[5], const Format *f, const UINT got[4], const Value *want, float steps) {
    UINT is[4] = {0}, must[4] = {0}, turn = spoils(k);
    int good = 1;
    for (UINT c = 0; c < 4; ++c) {
        const UINT n = f->part[c].bits, kind = f->part[c].kind;
        float number = want->f[c];
        if (!kind)
            continue;
        const int whole = kind == UINTS || kind == SINTS;
        is[c] = get(got, f->part[c].at, n), must[c] = whole ? want->u[c] & ones(n) : part_bits(f, c, number);
        if (turn)
            must[c] ^= 1u << (n > 1 ? n - 2 : 0), number = part_value(f, c, must[c]), turn = 0;
        if (whole)
            good &= is[c] == must[c];
        else if (kind == FLOATS)                    // Not a number lands nowhere.
            good &= magnitude(part_value(f, c, is[c]) - number) <= (n == 32 || steps <= 0 ? 0 : (steps < 1 ? 1 : steps) * unit(f, c, number));
        else {
            const float low = kind == SNORM ? -1 : 0;
            double place = number < low ? low : number > 1 ? 1 : number;
            place = (f->srgb && c < 3 ? to_srgb(place) : place) * ones(kind == SNORM ? n - 1 : n) - (double)step_of(kind, n, is[c]);
            good &= (place < 0 ? -place : place) <= steps + .001;
        }
    }
    count(k, good, at, is, must, 4);
}
// Numbers that are at most `slack` away. The journal has their bits. At most 4 words.
static inline void near_to(Check *k, const UINT at[5], const float *got, const float *want, const float *slack, UINT words) {
    Value is = {{0}}, must = {{0}};
    int good = 1;
    for (UINT i = 0; i < words; ++i) {
        is.f[i] = got[i], must.f[i] = want[i];
        if (!i && spoils(k))
            must.f[i] += 4 * slack[i] + magnitude(want[i]) / 2 + 1;
        const float away = magnitude(is.f[i] - must.f[i]);
        good &= is.u[i] == must.u[i] || away <= slack[i];           // Not a number is never near.
    }
    count(k, good, at, is.u, must.u, words);
}
// A texel that a shader gave back: the bits of whole numbers, the others with their slack.
static inline void like(Check *k, const UINT at[5], const Format *f, const UINT got[4], const Value *want, const float slack[4]) {
    Value is;
    for (UINT c = 0; c < 4; ++c)
        is.u[c] = got[c];
    if (integer(f))
        same(k, at, is.u, want->u, NULL, 4);
    else
        near_to(k, at, is.f, want->f, slack, 4);
}
// The line of the journal. Returns how many values were wrong.
static inline UINT finish(Check *k) {
    if (k->seen != k->total)
        say("? %u %s compared %u values and not %u", k->cell, k->step, k->seen, k->total);
    else if (k->bad)
        say("- %u %s bad=%u/%u %s", k->cell, k->step, k->bad, k->total, k->first);
    else
        say(". %u %s", k->cell, k->step);
    return k->bad;
}
