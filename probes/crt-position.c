#include <errno.h>
#include <fcntl.h>
#include <io.h>
#include <stdint.h>
#include <stdio.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)

uint64_t entry(void) {
    fpos_t pos;
    char buf[8];
    FILE *f = fopen("position.tmp", "w+bD");
    CHECK(f);
    int fd = _fileno(f);
    CHECK(fd >= 3 && _fwrite_nolock("A\r\nBC", 1, 5, f) == 5);
    CHECK(!_fflush_nolock(f) && !_commit(fd));
    CHECK(_filelengthi64(fd) == 5 && _tell(fd) == 5 && _eof(fd));
    CHECK(!_fseeki64_nolock(f, INT64_C(0x100000002), SEEK_SET));
    CHECK(!fgetpos(f, &pos) && pos == INT64_C(0x100000002));
    CHECK(!_fseek_nolock(f, 0, SEEK_SET));
    CHECK(!_fread_nolock_s(buf, 1, 1, 3, f) && errno == ERANGE && !buf[0]);
    CHECK(!fsetpos(f, &pos) && _telli64(fd) == INT64_C(0x100000002));
    CHECK(_getc_nolock(f) == EOF && feof(f));
    CHECK(!_chsize_s(fd, 6) && _filelength(fd) == 6);
    CHECK(_ftelli64_nolock(f) == pos);
    CHECK(_setmode(fd, _O_TEXT) == _O_BINARY);
    rewind(f);
    CHECK(!feof(f) && _fgetc_nolock(f) == 'A' && fgetc(f) == '\n');
    CHECK(ungetc('X', f) == 'X' && _ftell_nolock(f) == 1);
    CHECK(!fgetpos(f, &pos) && pos == 1);
    CHECK(_fread_nolock(buf, 1, 2, f) == 2 && buf[0] == 'X' && buf[1] == 'B');
    CHECK(!fsetpos(f, &pos) && _getc_nolock(f) == '\n');
    CHECK(_ungetc_nolock('Q', f) == 'Q');
    CHECK(!fseek(f, 0, SEEK_CUR) && getc(f) == '\n');
    CHECK(_fread_nolock_s(buf, sizeof buf, 1, 4, f) == 3 && feof(f));
    CHECK(buf[0] == 'B' && buf[1] == 'C' && !buf[2]);
    CHECK(ungetc('Z', f) == 'Z' && !feof(f) && getc(f) == 'Z');
    CHECK(getc(f) == EOF && !clearerr_s(f) && !feof(f));
    CHECK(!_chsize(fd, 2) && _filelength(fd) == 2 && _telli64(fd) == 6);
    CHECK(!_fclose_nolock(f));
    return 0x63706f73;
}
