#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <wincrypt.h>
#include <stdint.h>

#define CHECK(expr) do { if (!(expr)) return __LINE__; } while (0)

uint64_t entry(void) {
    static const BYTE abc[] = {
        0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea,
        0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23,
        0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c,
        0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad
    };
    HCRYPTPROV provider;
    HCRYPTHASH hash;
    DWORD n, value;
    BYTE out[34];
    CHECK(CryptAcquireContextW(&provider, NULL, NULL, PROV_RSA_AES, CRYPT_VERIFYCONTEXT));
    CHECK(CryptCreateHash(provider, CALG_SHA_256, 0, 0, &hash));
    CHECK(CryptHashData(hash, (const BYTE *)"a", 1, 0));
    n = sizeof(value);
    CHECK(CryptGetHashParam(hash, HP_ALGID, (BYTE *)&value, &n, 0));
    CHECK(n == 4 && value == CALG_SHA_256);
    CHECK(CryptGetHashParam(hash, HP_HASHSIZE, (BYTE *)&value, &n, 0));
    CHECK(n == 4 && value == sizeof(abc));
    CHECK(CryptGetHashParam(hash, HP_HASHVAL, NULL, &n, 0) && n == sizeof(abc));
    CHECK(CryptHashData(hash, NULL, 0, 0));
    CHECK(CryptHashData(hash, (const BYTE *)"bc", 2, CRYPT_USERDATA));
    out[0] = out[1] = out[33] = 0x5a;
    n--;
    CHECK(!CryptGetHashParam(hash, HP_HASHVAL, out + 1, &n, 0));
    CHECK(GetLastError() == ERROR_MORE_DATA && n == sizeof(abc) && out[1] == 0x5a);
    CHECK(!CryptHashData(hash, (const BYTE *)"d", 1, 0));
    CHECK(GetLastError() == (DWORD)NTE_BAD_HASH_STATE);
    for (int i = 0; i < 2; ++i) {
        CHECK(CryptGetHashParam(hash, HP_HASHVAL, out + 1, &n, 0));
        CHECK(n == sizeof(abc) && out[0] == 0x5a && out[33] == 0x5a);
        for (DWORD j = 0; j < n; ++j)
            CHECK(out[j + 1] == abc[j]);
        out[1] = 0;
    }
    CHECK(CryptDestroyHash(hash));
    CHECK(!CryptDestroyHash(hash) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(CryptReleaseContext(provider, 0));
    CHECK(CryptAcquireContextA(&provider, NULL, MS_ENH_RSA_AES_PROV_A, PROV_RSA_AES,
                               CRYPT_VERIFYCONTEXT | CRYPT_SILENT));
    CHECK(CryptCreateHash(provider, CALG_SHA_512, 0, 0, &hash));
    CHECK(CryptGetHashParam(hash, HP_HASHVAL, NULL, &n, 0) && n == 64);
    CHECK(CryptDestroyHash(hash) && CryptReleaseContext(provider, 0));
    CHECK(CryptAcquireContextW(&provider, NULL, MS_ENHANCED_PROV_W, PROV_RSA_FULL, CRYPT_VERIFYCONTEXT));
    CHECK(!CryptCreateHash(provider, CALG_SHA_256, 0, 0, &hash));
    CHECK(GetLastError() == (DWORD)NTE_BAD_ALGID && !hash);
    CHECK(CryptReleaseContext(provider, 0));
    return 0x48415348;
}
