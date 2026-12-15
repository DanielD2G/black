#define COBJMACROS
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0602
#include <windows.h>
#include <stdint.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define ANY MF_SOURCE_READER_ANY_STREAM
#define AUDIO MF_SOURCE_READER_FIRST_AUDIO_STREAM

static const WCHAR path[] = L"black-mf-avi.bin";
static const GUID zero;
static uint32_t avi[1024], *next = avi;

static uint32_t tag(const char *s) {
    return s[0] | s[1] << 8 | s[2] << 16 | (uint32_t)s[3] << 24;
}

static uint32_t *chunk(const char *id, unsigned words) {
    *next++ = tag(id);
    *next++ = words * 4;
    uint32_t *body = next;
    next += words;
    return body;
}

static uint32_t *list(const char *id, const char *type) {
    uint32_t *body = chunk(id, 1);
    *body = tag(type);
    return body;
}

static void finish(uint32_t *body) {
    body[-1] = (next - body) * 4;
}

static DWORD build_avi(void) {
    uint32_t *riff = list("RIFF", "AVI ");
    uint32_t *header = list("LIST", "hdrl");
    uint32_t *main = chunk("avih", 14);
    main[0] = 40000;
    main[4] = 4;
    main[6] = 2;
    main[8] = main[9] = 1;
    uint32_t *video = list("LIST", "strl");
    uint32_t *v = chunk("strh", 14);
    v[0] = tag("vids");
    v[1] = tag("DIB ");
    v[5] = 1;
    v[6] = 25;
    v[8] = 4;
    uint32_t *dib = chunk("strf", 10);
    dib[0] = 40;
    dib[1] = dib[2] = 1;
    dib[3] = 1 | 32 << 16;
    dib[5] = 4;
    finish(video);
    uint32_t *audio = list("LIST", "strl");
    uint32_t *a = chunk("strh", 14);
    a[0] = tag("auds");
    a[5] = a[11] = 2;
    a[6] = 16000;
    a[8] = 960;
    uint32_t *pcm = chunk("strf", 4);
    pcm[0] = 1 | 1 << 16;
    pcm[1] = 8000;
    pcm[2] = 16000;
    pcm[3] = 2 | 16 << 16;
    finish(audio);
    finish(header);

    uint32_t *movie = list("LIST", "movi");
    for (unsigned i = 0; i < 6; ++i) {
        uint32_t *record = list("LIST", "rec ");
        if (i % 2 == 0)
            *chunk("00db", 1) = 0xff090800 | (i / 2);
        uint32_t *data = chunk("01wb", 80);
        for (unsigned j = 0; j < 80; ++j) {
            uint32_t first = i * 160 + j * 2;
            data[j] = first | (first + 1) << 16;
        }
        finish(record);
    }
    *chunk("00db", 1) = 0xff090803;
    finish(movie);
    finish(riff);
    return (next - avi) * 4;
}

static const struct {
    DWORD stream;
    LONG time;
} expected[] = {
    {0, 0}, {0, 400000}, {1, 0}, {1, 200000}, {1, 400000}, {0, 800000},
    {1, 600000}, {1, 800000}, {0, 1200000}, {0, -1}, {1, 1000000}, {1, -1},
    {1, -1}, {0, 1200000}, {1, 601250}
};

uint64_t entry(void) {
    DWORD n, size = build_avi();
    IMFSourceReader *reader;
    IMFByteStream *stream;
    PROPVARIANT value = {0};
    HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL);
    CHECK(file != INVALID_HANDLE_VALUE);
    CHECK(WriteFile(file, "abc", 3, &n, NULL) && n == 3);
    CHECK(WriteFile(file, avi, size, &n, NULL) && n == size);
    CHECK(CloseHandle(file));
    CHECK(!MFStartup(MF_VERSION, MFSTARTUP_FULL));
    CHECK(!MFCreateFile(MF_ACCESSMODE_READ, MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_FILEFLAGS_NONE,
                        path, &stream));
    CHECK(!IMFByteStream_SetCurrentPosition(stream, 3));
    CHECK(!MFCreateSourceReaderFromByteStream(stream, NULL, &reader));
    IMFByteStream_Release(stream);
    CHECK(!IMFSourceReader_GetPresentationAttribute(reader, MF_SOURCE_READER_MEDIASOURCE,
              &MF_PD_DURATION, &value) && value.vt == VT_UI8 && value.uhVal.QuadPart == 1600000);
    for (unsigned i = 0; i < sizeof(expected) / sizeof(expected[0]); ++i) {
        IMFSample *sample;
        DWORD flags, actual;
        LONGLONG time, duration;
        if (i == 12 || i == 14) {
            value.vt = VT_I8;
            value.hVal.QuadPart = i == 12 ? 1300000 : 601250;
            CHECK(!IMFSourceReader_SetCurrentPosition(reader, &zero, &value));
        }
        CHECK(!IMFSourceReader_ReadSample(reader, i == 14 ? AUDIO : ANY, 0,
                  &actual, &flags, &time, &sample));
        CHECK(actual == expected[i].stream);
        if (expected[i].time < 0) {
            CHECK(flags == MF_SOURCE_READERF_ENDOFSTREAM && !sample);
            continue;
        }
        CHECK(!flags && sample && time == expected[i].time);
        CHECK(!IMFSample_GetSampleDuration(sample, &duration));
        IMFMediaBuffer *buffer;
        BYTE *bytes;
        CHECK(!IMFSample_ConvertToContiguousBuffer(sample, &buffer));
        CHECK(!IMFMediaBuffer_Lock(buffer, &bytes, NULL, &n));
        if (!actual) {
            CHECK(n == 4 && bytes[0] == time / 400000 && bytes[1] == 8 && bytes[2] == 9 &&
                  bytes[3] == 255 && duration == 400000);
        } else {
            unsigned first = time / 1250;
            CHECK(n == 2 * (160 - first % 160) && duration == n * 625);
            for (unsigned k = 0; k < n / 2; ++k)
                CHECK(((uint16_t *)bytes)[k] == k + first);
        }
        CHECK(!IMFMediaBuffer_Unlock(buffer));
        IMFMediaBuffer_Release(buffer);
        IMFSample_Release(sample);
    }
    IMFSourceReader_Release(reader);
    CHECK(DeleteFileW(path));
    CHECK(!MFShutdown());
    return 0x4d465302;
}
