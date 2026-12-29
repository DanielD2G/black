// A 32-bit program that does not bring the library of its compiler. Windows
// would not start it, and nothing here can answer for that library.
__declspec(dllimport) void *__cdecl memset(void *, int, unsigned);
__declspec(dllimport) void __stdcall ExitProcess(unsigned);
__declspec(dllimport) unsigned __stdcall GetTickCount(void);

void __stdcall entry(void) {
    char text[4];
    unsigned before = GetTickCount();
    memset(text, 1, sizeof text);
    ExitProcess(before - GetTickCount() > 1 ? text[0] : 2);
}
