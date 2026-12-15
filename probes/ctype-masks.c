#include <stdint.h>

__declspec(dllimport) int _isctype(int, int);
__declspec(dllimport) int __toascii(int);
__declspec(dllimport) int __iscsym(int);
__declspec(dllimport) int __iscsymf(int);
__declspec(dllimport) int _tolower(int);
__declspec(dllimport) int _toupper(int);
__declspec(dllimport) int tolower(int);
__declspec(dllimport) int toupper(int);

uint64_t entry(void) {
    uint64_t checks = 0;
    for (int c = -1; c <= 255; ++c) {
        int upper = c >= 'A' && c <= 'Z', lower = c >= 'a' && c <= 'z';
        int digit = c >= '0' && c <= '9';
        int space = (c >= 9 && c <= 13) || c == 32;
        int control = (c >= 0 && c < 32) || c == 127;
        int punct = c > 32 && c < 127 && !(upper || lower || digit);
        int hex = digit || (upper && c <= 'F') || (lower && c <= 'f');
        int flags = upper + 2 * lower + 4 * digit + 8 * space + 16 * punct +
                    32 * control + 64 * (c == 32) + 128 * hex;
        for (int mask = 0; mask < 512; ++mask) {
            if (_isctype(c, mask) != (flags & mask))
                return 1;
            ++checks;
        }
        if (__toascii(c) != (c & 127) || __iscsym(c) != (upper || lower || digit || c == '_') ||
            __iscsymf(c) != (upper || lower || c == '_'))
            return 2;
        if (_tolower(c) != c + 32 || _toupper(c) != c - 32 ||
            tolower(c) != c + 32 * upper || toupper(c) != c - 32 * lower)
            return 3;
    }
    return checks;
}
