#define COBJMACROS
#define WIN32_LEAN_AND_MEAN
#define _WIN32_WINNT 0x0602
#include <windows.h>
#include <stdint.h>
#include <mfapi.h>
#include <mfidl.h>
#include <mfreadwrite.h>
#include <mferror.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define ANY MF_SOURCE_READER_ANY_STREAM
#define AUDIO MF_SOURCE_READER_FIRST_AUDIO_STREAM
#define TICKS(f) ((LONGLONG)(f) * 10000000 / RATE)
enum { RATE = 44100, FRAMES = 2066 };
static const WCHAR path[] = L"black-mf-stream.bin";
static const GUID zero;
static const GUID file_size = {0x6c990d34, 0xbb8e, 0x477a, {0x85,0x98,0x0d,0x5d,0x96,0xfc,0xd8,0x8a}};
static const BYTE prefix[] = {0, 8, 2, 0, 3, 4, 9, 0, 0, 0, 1};
static const BYTE suffix[] = {0xde, 0xad, 0xbe, 0xef};
static struct {
    uint32_t header[11];
    int16_t pcm[FRAMES];
} wave = {{0x46464952, 36 + FRAMES * 2, 0x45564157, 0x20746d66, 16,
           0x10001, RATE, RATE * 2, 0x100002, 0x61746164, FRAMES * 2}, {0}};

static HRESULT seek(IMFSourceReader *reader, unsigned frame) {
    PROPVARIANT value = {0};
    value.vt = VT_I8;
    value.hVal.QuadPart = TICKS(frame);
    return IMFSourceReader_SetCurrentPosition(reader, &zero, &value);
}

static unsigned packet(IMFSourceReader *reader, unsigned from, unsigned to, BOOL discontinuity) {
    IMFSample *sample;
    IMFMediaBuffer *buffer;
    DWORD flags, actual, length;
    LONGLONG time, duration;
    BYTE *data;
    CHECK(!IMFSourceReader_ReadSample(reader, ANY, 0, &actual, &flags, &time, &sample));
    CHECK(!flags && !actual && sample && time == TICKS(from));
    CHECK(!IMFSample_GetSampleDuration(sample, &duration) && time + duration == TICKS(to));
    if (discontinuity) {
        UINT32 value;
        CHECK(!IMFSample_GetUINT32(sample, &MFSampleExtension_Discontinuity, &value) && value);
    }
    CHECK(!IMFSample_ConvertToContiguousBuffer(sample, &buffer));
    CHECK(!IMFMediaBuffer_Lock(buffer, &data, NULL, &length) && length == (to - from) * 2);
    for (unsigned i = from; i < to; ++i)
        CHECK(((int16_t *)data)[i - from] == wave.pcm[i]);
    CHECK(!IMFMediaBuffer_Unlock(buffer));
    IMFMediaBuffer_Release(buffer);
    IMFSample_Release(sample);
    return 0;
}

uint64_t entry(void) {
    IMFByteStream *stream;
    IMFSourceResolver *resolver;
    IMFSourceReader *direct, *resolved, *invalid;
    IUnknown *source;
    IMFSample *sample;
    MF_OBJECT_TYPE kind;
    PROPVARIANT value = {0};
    QWORD offset, size;
    DWORD n, flags;
    unsigned error;
    for (unsigned i = 0; i < FRAMES; ++i)
        wave.pcm[i] = (int16_t)(i * 113 + 41);
    HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL);
    CHECK(file != INVALID_HANDLE_VALUE);
    CHECK(WriteFile(file, prefix, sizeof(prefix), &n, NULL) && n == sizeof(prefix));
    CHECK(WriteFile(file, &wave, sizeof(wave), &n, NULL) && n == sizeof(wave));
    CHECK(WriteFile(file, suffix, sizeof(suffix), &n, NULL) && n == sizeof(suffix));
    CHECK(CloseHandle(file));
    CHECK(!MFStartup(MF_VERSION, MFSTARTUP_FULL));
    CHECK(!MFCreateFile(MF_ACCESSMODE_READ, MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_FILEFLAGS_NONE,
                        path, &stream));
    CHECK(!IMFByteStream_GetLength(stream, &size));
    CHECK(size == sizeof(prefix) + sizeof(wave) + sizeof(suffix));
    CHECK(!IMFByteStream_Seek(stream, msoBegin, sizeof(prefix),
              MFBYTESTREAM_SEEK_FLAG_CANCEL_PENDING_IO, &offset) && offset == sizeof(prefix));
    CHECK(!MFCreateSourceReaderFromByteStream(stream, NULL, &direct));
    CHECK(!IMFByteStream_GetCurrentPosition(stream, &offset) && offset == sizeof(prefix));
    CHECK(!MFCreateSourceResolver(&resolver));
    CHECK(!IMFSourceResolver_CreateObjectFromByteStream(resolver, stream, NULL,
              MF_RESOLUTION_MEDIASOURCE, NULL, &kind, &source) && kind == MF_OBJECT_MEDIASOURCE);
    CHECK(!IMFByteStream_SetCurrentPosition(stream, size));
    CHECK(FAILED(MFCreateSourceReaderFromByteStream(stream, NULL, &invalid)) && !invalid);
    CHECK(!MFCreateSourceReaderFromMediaSource((IMFMediaSource *)source, NULL, &resolved));
    CHECK(!IMFSourceReader_GetPresentationAttribute(resolved, MF_SOURCE_READER_MEDIASOURCE,
              &file_size, &value) && value.vt == VT_UI8 && value.uhVal.QuadPart == size - sizeof(prefix));
    CHECK(!IMFSourceReader_GetPresentationAttribute(direct, MF_SOURCE_READER_MEDIASOURCE,
              &MF_PD_DURATION, &value) && value.vt == VT_UI8 && value.uhVal.QuadPart == TICKS(FRAMES));
    CHECK(!seek(direct, 3) && !seek(direct, FRAMES - 9));
    CHECK(!IMFSourceReader_Flush(direct, MF_SOURCE_READER_ALL_STREAMS));
    CHECK(!IMFSourceReader_ReadSample(direct, AUDIO, MF_SOURCE_READER_CONTROLF_DRAIN,
              NULL, &flags, NULL, &sample) && !flags && !sample);
    CHECK(!IMFByteStream_GetCurrentPosition(stream, &offset) && offset == size);
    if ((error = packet(direct, FRAMES - 9, FRAMES, TRUE))) return error;
    CHECK(!IMFByteStream_GetCurrentPosition(stream, &offset) && offset == size - sizeof(suffix));
    for (unsigned i = 0; i < 2; ++i) {
        CHECK(!IMFSourceReader_ReadSample(direct, ANY, 0, NULL, &flags, NULL, &sample));
        CHECK(flags == MF_SOURCE_READERF_ENDOFSTREAM && !sample);
    }
    if ((error = packet(resolved, 0, 1024, TRUE))) return error;
    CHECK(!seek(direct, 19));
    if ((error = packet(direct, 19, 1043, TRUE))) return error;
    if ((error = packet(resolved, 1024, 2048, FALSE))) return error;
    CHECK(!seek(resolved, 100));
    CHECK(!IMFMediaSource_Shutdown((IMFMediaSource *)source));
    sample = (IMFSample *)(uintptr_t)1;
    CHECK(IMFSourceReader_ReadSample(resolved, ANY, 0, NULL, &flags, NULL, &sample) == MF_E_SHUTDOWN);
    CHECK(!sample && flags == MF_SOURCE_READERF_ERROR);
    IMFSourceReader_Release(resolved);
    IUnknown_Release(source);
    IMFSourceResolver_Release(resolver);
    IMFByteStream_Release(stream);
    if ((error = packet(direct, 1043, FRAMES, FALSE))) return error;
    IMFSourceReader_Release(direct);
    CHECK(DeleteFileW(path));
    CHECK(!MFShutdown());
    return 0x4d465301;
}
