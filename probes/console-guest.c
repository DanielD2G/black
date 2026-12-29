#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

uint64_t entry(void) {
    WCHAR text[32] = {42, 42, 42, 42};
    char bytes[16];
    DWORD count, mode;
    CHECK(FreeConsole());
    CHECK(!GetConsoleTitleW(text, 32) && GetLastError() == ERROR_INVALID_HANDLE && text[0] == 42);
    CHECK(!AttachConsole(ATTACH_PARENT_PROCESS) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(!AttachConsole(GetCurrentProcessId()) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(GetStdHandle(42) == INVALID_HANDLE_VALUE && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(!AttachConsole(0) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(AllocConsole());
    CHECK(!AllocConsole() && GetLastError() == ERROR_ACCESS_DENIED);
    CHECK(!AttachConsole(ATTACH_PARENT_PROCESS) && GetLastError() == ERROR_ACCESS_DENIED);
    HANDLE input = GetStdHandle(STD_INPUT_HANDLE);
    HANDLE output = GetStdHandle(STD_OUTPUT_HANDLE);
    HANDLE error = GetStdHandle(STD_ERROR_HANDLE);
    CHECK(input && output && error && input != output && output != error);
    CHECK(GetFileType(output) == FILE_TYPE_CHAR && GetFileType(input) == FILE_TYPE_CHAR);
    CHECK(!SetConsoleCtrlHandler(NULL, TRUE) && GetLastError() == ERROR_NOT_SUPPORTED);
    CHECK(GetConsoleOutputCP() == 437 && GetConsoleCP() == 437);
    CHECK(GetConsoleMode(output, &mode) && mode == (ENABLE_PROCESSED_OUTPUT | ENABLE_WRAP_AT_EOL_OUTPUT));
    CHECK(GetNumberOfConsoleInputEvents(input, &count) && count == 0);
    CHECK(!ReadConsoleW(input, text, 1, &count, NULL) && GetLastError() == ERROR_NOT_SUPPORTED);
    CHECK(!WriteConsoleW(input, L"X", 1, &count, NULL) && GetLastError() == ERROR_INVALID_HANDLE);

    CHECK(SetConsoleTitleA("caf\x82"));
    CHECK(GetConsoleTitleW(text, 2) == 4 && text[0] == 'c' && text[1] == 0 && text[2] == 42);
    CHECK(GetConsoleTitleW(text, 32) == 4 && text[3] == 0xe9 && !text[4]);
    CHECK(SetConsoleTitleW(L"\x03a9"));
    CHECK(GetConsoleTitleA(bytes, 16) == 1 && (BYTE)bytes[0] == 0xea && bytes[1] == 0);
    CHECK(!GetConsoleTitleW(NULL, 0));
    CHECK(GetConsoleOriginalTitleA(bytes, 16) > 1);
    CHECK(GetConsoleOriginalTitleW(text, 32) > 1);
    CHECK(SetConsoleTitleW(L"") && GetConsoleTitleW(text, 32) == 0 && !text[0]);

    CONSOLE_SCREEN_BUFFER_INFO info;
    CHECK(!SetConsoleScreenBufferSize(output, ((COORD){1, 1})) && GetLastError() == ERROR_INVALID_PARAMETER);
    CHECK(SetConsoleScreenBufferSize(output, ((COORD){120, 40})));
    CHECK(SetConsoleCursorPosition(output, ((COORD){118, 1})));
    CHECK(SetConsoleTextAttribute(output, 14));
    CHECK(WriteConsoleA(output, "A\x82", 2, &count, NULL) && count == 2);
    CHECK(WriteConsoleW(error, L"\x6c34", 1, &count, NULL) && count == 1);
    CHECK(WriteFile(output, "Z", 1, &count, NULL) && count == 1);
    CHECK(GetConsoleScreenBufferInfo(error, &info));
    CHECK(info.dwSize.X == 120 && info.dwSize.Y == 40 && info.wAttributes == 14);
    CHECK(info.dwCursorPosition.X == 2 && info.dwCursorPosition.Y == 2);
    CHECK(ReadConsoleOutputCharacterW(output, text, 4, ((COORD){118, 1}), &count) && count == 4);
    CHECK(text[0] == 'A' && text[1] == 0xe9 && text[2] == 0x6c34 && text[3] == 'Z');
    CHECK(ReadConsoleOutputCharacterA(output, bytes, 4, ((COORD){118, 1}), &count) && count == 4);
    CHECK((BYTE)bytes[1] == 0x82 && bytes[2] == '?' && bytes[3] == 'Z');
    OVERLAPPED ov = {0};
    CHECK(!WriteFile(output, "x", 1, &count, &ov) && GetLastError() == ERROR_NOT_SUPPORTED);
    WORD attr[4];
    CHECK(ReadConsoleOutputAttribute(error, attr, 4, ((COORD){118, 1}), &count) && count == 4);
    CHECK(attr[0] == 14 && attr[2] == 14);
    CHECK(SetConsoleMode(error, 1) && GetConsoleMode(output, &mode) && mode == 1);
    CHECK(CloseHandle(error) && !GetConsoleMode(error, &mode));
    HANDLE reader, writer;
    CHECK(CreatePipe(&reader, &writer, NULL, 0));
    CHECK(SetStdHandle(STD_ERROR_HANDLE, writer));
    CHECK(FreeConsole() && FreeConsole());
    CHECK(!GetConsoleMode(output, &mode) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(!GetStdHandle(STD_INPUT_HANDLE) && !GetStdHandle(STD_OUTPUT_HANDLE));
    CHECK(GetStdHandle(STD_ERROR_HANDLE) == writer && GetFileType(writer) == FILE_TYPE_PIPE);
    CHECK(WriteFile(writer, "x", 1, &count, NULL) && count == 1);
    CHECK(ReadFile(reader, bytes, 1, &count, NULL) && count == 1 && bytes[0] == 'x');
    CHECK(CloseHandle(reader) && CloseHandle(writer));
    CHECK(AllocConsole() && GetStdHandle(STD_OUTPUT_HANDLE) != output);
    CHECK(!CloseHandle(output) && GetLastError() == ERROR_INVALID_HANDLE);
    CHECK(FreeConsole());
    return 0x617707;
}
