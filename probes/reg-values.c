#include <windows.h>
#include <stdint.h>
#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define PROC(x) __typeof__(&x) p##x = (__typeof__(&x))(void *)GetProcAddress(kb, #x); CHECK(p##x)
uint64_t entry(void) {
    HMODULE kb = GetModuleHandleA("kernelbase.dll");
    PROC(RegOpenKeyExW);
    PROC(RegEnumValueW);
    PROC(RegQueryValueExW);
    PROC(RegCloseKey);
    HKEY k, read;
    CHECK(!RegCreateKeyW(HKEY_CURRENT_USER, L"Software\\EnumTest", &k));
    CHECK(!RegSetValueExW(k,L"Mixed",0,REG_SZ,(const BYTE *)L"test",10));
    CHECK(!pRegOpenKeyExW(HKEY_CURRENT_USER, L"Software\\EnumTest",0,KEY_QUERY_VALUE,&read));
    WCHAR name[8], value[8];
    DWORD n = 3, bytes = sizeof value, type;
    CHECK(pRegEnumValueW(read,0,name,&n,NULL,&type,(BYTE *)value,&bytes) == ERROR_MORE_DATA);
    CHECK(n == 3 && bytes == 10 && type == REG_SZ);
    n = 8;
    CHECK(!pRegEnumValueW(read,0,name,&n,NULL,&type,(BYTE *)value,&bytes));
    CHECK(n == 5 && name[0] == 'M' && name[4] == 'd' && !name[5] && value[0] == 't' && !value[4]);
    CHECK(!pRegQueryValueExW(read,name,NULL,&type,NULL,&bytes) && bytes == 10);
    CHECK(pRegEnumValueW(read,1,name,&n,NULL,NULL,NULL,NULL) == ERROR_NO_MORE_ITEMS);
    char ansi[6], out[5];
    n = 6; bytes = 5;
    CHECK(!RegEnumValueA(read,0,ansi,&n,NULL,&type,(BYTE *)out,&bytes));
    CHECK(ansi[0] == 'M' && !ansi[5] && !out[4] && bytes == 5);
    CHECK(!pRegCloseKey(read) && !RegCloseKey(k));
    return 0x52454756;
}
