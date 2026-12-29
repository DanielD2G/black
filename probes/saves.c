#define _WIN32_WINNT 0x0601
#include <windows.h>
#include <stdint.h>

/* A game that keeps saving, for tools/check-saves. The last letter of the
   command line picks what it does. */
#define CHECK(x) do { if (!(x)) ExitProcess(__LINE__); } while (0)
#define WORDS 65536
#define FOLDER L"C:\\Users\\Player\\Saved Games\\Check"

static uint32_t data[WORDS];
static const WCHAR slot[] = FOLDER L"\\Slot One.SAV", fresh[] = FOLDER L"\\Slot One.tmp";
static const WCHAR index_file[] = FOLDER L"\\Index.dat", beside[] = L"Beside.cfg";

static void fill(uint32_t turn) {
    for (uint32_t i = 0; i < WORDS; ++i) data[i] = turn * 2654435761u + i;
    data[0] = turn;
}

static HANDLE store(const WCHAR *name, DWORD size) {
    DWORD done;
    HANDLE h = CreateFileW(name, GENERIC_WRITE, 0, NULL, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, NULL);
    CHECK(h != INVALID_HANDLE_VALUE);
    /* In pieces, so that there is a middle to die in. */
    for (DWORD at = 0; at < size; at += done) {
        DWORD n = size - at < 16384 ? size - at : 16384;
        CHECK(WriteFile(h, (char *)data + at, n, &done, NULL) && done == n);
    }
    return h;
}

static uint32_t load(const WCHAR *name, DWORD size) {
    DWORD done;
    HANDLE h = CreateFileW(name, GENERIC_READ, FILE_SHARE_READ, NULL, OPEN_EXISTING, 0, NULL);
    if (h == INVALID_HANDLE_VALUE) return 0;
    CHECK(GetFileSize(h, NULL) == size);
    CHECK(ReadFile(h, data, size, &done, NULL) && done == size);
    CHECK(CloseHandle(h));
    uint32_t turn = data[0];
    for (uint32_t i = 1; i < size / 4; ++i) CHECK(data[i] == turn * 2654435761u + i);
    return turn;
}

uint64_t entry(void) {
    const WCHAR *line = GetCommandLineW();
    while (line[1]) ++line;
    CreateDirectoryW(L"C:\\Users\\Player\\Saved Games", NULL);
    CreateDirectoryW(FOLDER, NULL);
    uint32_t turn = load(slot, sizeof(data)), listed = load(index_file, 4096);
    uint32_t other = load(beside, 4096);
    /* The slot is always saved first, and at most one turn ahead. */
    CHECK(turn == listed || turn == listed + 1);
    CHECK(listed == other || listed == other + 1);
    if (*line == 'r') return 0x5a000000 | turn;
    if (*line == 'h') {
        fill(turn + 1);
        store(slot, sizeof(data) / 2);
        for (;;) Sleep(1000);
    }
    for (int left = *line == 'o' ? 1 : -1; left; --left) {
        fill(++turn);
        switch (turn % 4) {
        case 0:
            CHECK(CloseHandle(store(slot, sizeof(data))));
            break;
        case 1:
            CHECK(CloseHandle(store(fresh, sizeof(data))));
            CHECK(MoveFileExW(fresh, slot, MOVEFILE_REPLACE_EXISTING));
            break;
        case 2:
            CHECK(CloseHandle(store(fresh, sizeof(data))));
            CHECK(ReplaceFileW(slot, fresh, FOLDER L"\\Slot One.bak", 0, NULL, NULL));
            break;
        default:
            CHECK(CloseHandle(store(fresh, sizeof(data))));
            CHECK(DeleteFileW(slot));
            CHECK(MoveFileW(fresh, slot));
        }
        CHECK(CloseHandle(store(index_file, 4096)));
        CHECK(CloseHandle(store(beside, 4096)));
        if (left < 0) Sleep(turn % 7 * 10);
    }
    return 0x5a000000 | turn;
}
