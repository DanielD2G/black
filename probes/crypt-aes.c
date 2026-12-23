#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <wincrypt.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

uint64_t entry(void) {
    static const struct { BLOBHEADER hdr; DWORD n; BYTE key[16]; } blob = {
        {PLAINTEXTKEYBLOB,CUR_BLOB_VERSION,0,CALG_AES_128},16,{0}
    };
    static const BYTE first[16] = {
        0x66,0xe9,0x4b,0xd4,0xef,0x8a,0x2c,0x3b,0x88,0x4c,0xfa,0x59,0xca,0x34,0x2b,0x2e
    };
    BYTE data[32]={0};
    HCRYPTPROV prov;
    HCRYPTKEY key;
    CHECK(CryptAcquireContextA(&prov,NULL,NULL,PROV_RSA_AES,CRYPT_VERIFYCONTEXT));
    CHECK(CryptImportKey(prov,(const BYTE *)&blob,sizeof(blob),0,0,&key));
    DWORD n=16;
    CHECK(CryptEncrypt(key,0,TRUE,0,NULL,&n,0) && n==32);
    n=16;
    CHECK(!CryptEncrypt(key,0,TRUE,0,data,&n,16) && GetLastError()==ERROR_MORE_DATA && n==32);
    n=16;
    CHECK(CryptEncrypt(key,0,TRUE,0,data,&n,32) && n==32);
    for (int i=0;i<16;i++) CHECK(data[i]==first[i]);
    CHECK(CryptDecrypt(key,0,TRUE,0,data,&n) && n==16);
    for (int i=0;i<16;i++) CHECK(!data[i]);
    CHECK(CryptDestroyKey(key) && CryptReleaseContext(prov,0));
    return 0x41455331;
}
