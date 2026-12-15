#include <windows.h>
#include <errno.h>
#include <fcntl.h>
#include <io.h>
#include <share.h>
#include <stdint.h>
#include <stdio.h>
#include <sys/stat.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

__declspec(dllimport) int _sopen_dispatch(const char *, int, int, int, int *, int);
__declspec(dllimport) int _wsopen_dispatch(const wchar_t *, int, int, int, int *, int);

uint64_t entry(void) {
    DWORD count;
    char buf[8];
    HANDLE h = CreateFileA("bridge.tmp", GENERIC_READ | GENERIC_WRITE, 0,
                           NULL, CREATE_NEW, FILE_FLAG_DELETE_ON_CLOSE, NULL);
    CHECK(h != INVALID_HANDLE_VALUE);
    CHECK(WriteFile(h, "A", 1, &count, NULL) && count == 1);
    int fd = _open_osfhandle((intptr_t)h, _O_BINARY | _O_RDWR);
    CHECK(fd >= 3 && (HANDLE)_get_osfhandle(fd) == h);
    FILE *f = _wfdopen(fd, L"r+b");
    CHECK(f && _fileno(f) == fd && ftell(f) == 1);
    CHECK(fwrite("B", 1, 1, f) == 1 && !fflush(f));
    CHECK(SetFilePointer(h, 0, NULL, FILE_BEGIN) == 0);
    CHECK(ReadFile(h, buf, 1, &count, NULL) && count == 1 && buf[0] == 'A');
    CHECK(fgetc(f) == 'B');
    int other = _dup(fd);
    CHECK(other >= 3 && other != fd && !fclose(f));
    CHECK(_get_osfhandle(fd) == -1 && errno == EBADF);
    CHECK(_lseeki64(other, 0, SEEK_CUR) == 2 && !_close(other));
    CHECK(GetFileAttributesA("bridge.tmp") == INVALID_FILE_ATTRIBUTES);
    CHECK(!_wsopen_dispatch(L"share.tmp", _O_CREAT | _O_RDWR | _O_BINARY,
                            _SH_DENYWR, _S_IREAD | _S_IWRITE, &fd, 1));
    int second = 42;
    CHECK(_sopen_dispatch("share.tmp", _O_WRONLY, _SH_DENYNO, 0, &second, 0) == EACCES);
    CHECK(second == -1 && errno == EACCES);
    f = _fdopen(fd, "wb");
    CHECK(f && fputc('Z', f) == 'Z');
    FILE *next = NULL;
    CHECK(!_wfreopen_s(&next, L"share.tmp", L"rb", f));
    CHECK(next == f && fgetc(f) == 'Z');
    CHECK(!freopen("absent.tmp", "rb", f) && errno == ENOENT);
    CHECK(DeleteFileA("share.tmp"));
    return 0x63737472;
}
