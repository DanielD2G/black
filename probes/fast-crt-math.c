// Independent x64 DLL oracle. Build instructions live with the Rust test.
// Use the x87 instruction path, without importing another CRT.
// M3 Pro vs translated x87, 128 inputs per precision per operation:
// 2140/2304 bit-identical. exp(double) differed by at most 2 ULP,
// sin/cos/tan/pow/atan2 by at most 1. sqrt/log/fmod matched exactly.
// This is a sample, not a bound. BLACK_NATIVE_CRT=0 disables substitution.
#define EXPORT __declspec(dllexport)
#define SCALE "fld %%st(0); frndint; fxch; fsub %%st(1); f2xm1; fld1; faddp; fscale; fstp %%st(1)"
#define UNARY(T, name, op) \
    EXPORT T name(T x) { T z; __asm__(op : "=t"(z) : "0"(x)); return z; }
#define BINARY(T, name, op) \
    EXPORT T name(T x, T y) { T z; __asm__(op : "=t"(z) : "0"(x), "u"(y) : "st(1)"); return z; }
#define MATH(T, suffix) \
    UNARY(T, sin##suffix, "fsin") \
    UNARY(T, cos##suffix, "fcos") \
    UNARY(T, tan##suffix, "fptan; fstp %%st(0)") \
    UNARY(T, sqrt##suffix, "fsqrt") \
    UNARY(T, log##suffix, "fldln2; fxch; fyl2x") \
    UNARY(T, exp##suffix, "fldl2e; fmulp; " SCALE) \
    BINARY(T, pow##suffix, "fyl2x; " SCALE) \
    BINARY(T, atan2##suffix, "fxch; fpatan") \
    BINARY(T, fmod##suffix, "fprem; fstp %%st(1)")
MATH(double, )
MATH(float, f)
