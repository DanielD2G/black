#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <wincrypt.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

uint64_t entry(void) {
    const BYTE data[]={0xab,0xcd,0xef};
    char out[8];
    WCHAR wide[8];
    DWORD n=0;
    CHECK(CryptBinaryToStringA(data,3,CRYPT_STRING_BASE64,NULL,&n) && n==7);
    n=4;
    CHECK(!CryptBinaryToStringA(data,3,CRYPT_STRING_BASE64,out,&n) && GetLastError()==ERROR_MORE_DATA && n==7);
    CHECK(CryptBinaryToStringA(data,3,CRYPT_STRING_BASE64,out,&n) && n==6);
    for (int i=0;i<7;i++) CHECK(out[i]=="q83v\r\n"[i]);
    n=8;
    CHECK(CryptBinaryToStringW(data,3,CRYPT_STRING_HEXRAW|CRYPT_STRING_NOCRLF,wide,&n) && n==6);
    for (int i=0;i<7;i++) CHECK(wide[i]==L"abcdef"[i]);
    HMODULE crypt=GetModuleHandleA("crypt32.dll");
    CHECK(crypt && GetProcAddress(crypt,"CryptMsgOpenToDecode") && GetProcAddress(crypt,"CryptDecodeObjectEx"));
    CHECK(!CertFindCertificateInStore(NULL,X509_ASN_ENCODING,0,CERT_FIND_ANY,NULL,NULL));
    CHECK(GetLastError()==(DWORD)CRYPT_E_NOT_FOUND);
    static const BYTE envelope[]={0x30,0x12,0x06,0x09,0x2a,0x86,0x48,0x86,0xf7,0x0d,1,7,1,0xa0,5,4,3,0x61,0x62,0x63};
    HCRYPTMSG msg=CryptMsgOpenToDecode(PKCS_7_ASN_ENCODING,0,0,0,NULL,NULL);
    CHECK(msg && CryptMsgUpdate(msg,envelope,sizeof(envelope),TRUE));
    n=sizeof(out);
    CHECK(CryptMsgGetParam(msg,CMSG_CONTENT_PARAM,0,out,&n) && n==3 && out[0]=='a' && out[2]=='c');
    CHECK(!CryptMsgUpdate(msg,envelope,sizeof(envelope),TRUE) && GetLastError()==(DWORD)CRYPT_E_MSG_ERROR);
    CHECK(CryptMsgClose(msg));
    HCERTSTORE store=CertOpenStore(CERT_STORE_PROV_MEMORY,0,0,0,NULL);
    CHECK(store && CertCloseStore(store,0));
    CRYPT_DATA_BLOB blob={sizeof(envelope),(PBYTE)envelope};
    DWORD encoding=0, content=0, format=0;
    CHECK(CryptQueryObject(CERT_QUERY_OBJECT_BLOB,&blob,CERT_QUERY_CONTENT_FLAG_PKCS7_UNSIGNED,
                           CERT_QUERY_FORMAT_FLAG_BINARY,0,&encoding,&content,&format,&store,&msg,NULL));
    CHECK(encoding==(X509_ASN_ENCODING|PKCS_7_ASN_ENCODING) && content==CERT_QUERY_CONTENT_PKCS7_UNSIGNED);
    CHECK(format==CERT_QUERY_FORMAT_BINARY && msg && store);
    CHECK(CryptMsgClose(msg) && CertCloseStore(store,0));
    blob.cbData--;
    CHECK(!CryptQueryObject(CERT_QUERY_OBJECT_BLOB,&blob,CERT_QUERY_CONTENT_FLAG_PKCS7_UNSIGNED,
                            CERT_QUERY_FORMAT_FLAG_BINARY,0,NULL,NULL,NULL,&store,&msg,NULL));
    CHECK(!msg && !store && GetLastError()==(DWORD)CRYPT_E_NO_MATCH);
    HMODULE asn=LoadLibraryA("msasn1.dll");
    uint64_t *(WINAPI *create)(DWORD,DWORD,DWORD,DWORD,void*,void*,void*,void*,DWORD)
        =(void *)GetProcAddress(asn,"ASN1_CreateModule");
    void (WINAPI *close_module)(void*)=(void *)GetProcAddress(asn,"ASN1_CloseModule");
    CHECK(create && close_module && !create(1,1,1,1,NULL,out,out,out,17));
    uint64_t *module=create(1,1,2,3,out,wide,&n,&n,17);
    CHECK(module && module[0]==0x100000011ULL && module[1]==0x300000002ULL);
    CHECK(module[4]==(uintptr_t)out && module[5]==(uintptr_t)wide);
    close_module(module);
    HMODULE net=LoadLibraryA("cryptnet.dll");
    __typeof__(&CryptRetrieveObjectByUrlW) retrieve=(void *)GetProcAddress(net,"CryptRetrieveObjectByUrlW");
    void *result=NULL;
    CHECK(retrieve && !retrieve(L"https://invalid.invalid",NULL,CRYPT_CACHE_ONLY_RETRIEVAL,
                               0,&result,NULL,NULL,NULL,NULL) && GetLastError()==ERROR_FILE_NOT_FOUND);
    BOOLEAN (WINAPI *rng)(void*,ULONG)=(void *)GetProcAddress(LoadLibraryA("cryptbase.dll"),"SystemFunction036");
    CHECK(rng && rng(out,sizeof out));
    return 0x42494e31;
}
