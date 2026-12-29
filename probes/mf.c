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
#define AUDIO MF_SOURCE_READER_FIRST_AUDIO_STREAM
#define RATE 44100
#define FRAMES (2 * RATE + 13)
#define TICKS(n) ((LONGLONG)(n) * 10000000 / RATE)
#define VIDEO MF_SOURCE_READER_FIRST_VIDEO_STREAM
#define WIDTH 57
#define HEIGHT 19
#define PITCH ((WIDTH * 3 + 3) & ~3)
#define FRAME_BYTES (HEIGHT * PITCH)
#define VIDEO_FRAMES 9
#define VTIME(n) ((LONGLONG)(n) * 10010000000LL / 30000)
#define AVI_ID(a,b,c,d) ((a) | (b) << 8 | (c) << 16 | (d) << 24)

static const WCHAR path[] = L"black-mf-test.wav";
static const GUID zero;
static struct {
    uint32_t header[11];
    int16_t pcm[FRAMES][2];
} wav = {{0x46464952, 36 + FRAMES * 4, 0x45564157, 0x20746d66, 16,
          0x20001, RATE, RATE * 4, 0x100004, 0x61746164, FRAMES * 4}, {{0}}};

static struct {
    uint32_t header[56];
    struct {
        uint32_t id, size;
        BYTE rows[HEIGHT][PITCH];
    } frames[VIDEO_FRAMES];
} avi = { .header = {
    AVI_ID('R','I','F','F'), sizeof(avi) - 8, AVI_ID('A','V','I',' '),
    AVI_ID('L','I','S','T'), 192, AVI_ID('h','d','r','l'),
    AVI_ID('a','v','i','h'), 56, 33367, FRAME_BYTES * 30, 0, 0, VIDEO_FRAMES, 0, 1,
    FRAME_BYTES, WIDTH, HEIGHT, 0, 0, 0, 0,
    AVI_ID('L','I','S','T'), 116, AVI_ID('s','t','r','l'),
    AVI_ID('s','t','r','h'), 56, AVI_ID('v','i','d','s'), AVI_ID('D','I','B',' '),
    0, 0, 0, 1001, 30000, 0, VIDEO_FRAMES, FRAME_BYTES, 0xffffffff, 0, 0, WIDTH | HEIGHT << 16,
    AVI_ID('s','t','r','f'), 40, 40, WIDTH, HEIGHT, 1 | 24 << 16, 0, FRAME_BYTES, 0, 0, 0, 0,
    AVI_ID('L','I','S','T'), 4 + VIDEO_FRAMES * (8 + FRAME_BYTES), AVI_ID('m','o','v','i')
}};

static unsigned video(void) {
    const WCHAR name[] = L"black-mf-test.avi";
    IMFSourceReader *reader;
    IMFMediaType *type;
    IMFSample *sample;
    IMFMediaBuffer *buffer;
    DWORD count, flags, size;
    LONGLONG time, duration;
    UINT32 image_size;
    LONG stride;
    UINT64 value;
    BYTE *data;
    static BYTE top_down[HEIGHT][WIDTH * 3];
    PROPVARIANT position = {0};
    for (unsigned f = 0; f < VIDEO_FRAMES; ++f) {
        avi.frames[f].id = AVI_ID('0','0','d','b');
        avi.frames[f].size = FRAME_BYTES;
        for (unsigned y = 0; y < HEIGHT; ++y) {
            BYTE *row = avi.frames[f].rows[HEIGHT - 1 - y];
            for (unsigned x = 0; x < WIDTH; ++x) {
                row[3 * x] = x + f;
                row[3 * x + 1] = y * 7;
                row[3 * x + 2] = 240 - f * 23;
            }
            row[PITCH - 1] = 0xd7;
        }
    }
    HANDLE file = CreateFileW(name, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL);
    CHECK(file != INVALID_HANDLE_VALUE);
    CHECK(WriteFile(file, &avi, sizeof(avi), &count, NULL) && count == sizeof(avi));
    CHECK(CloseHandle(file));
    CHECK(!MFCreateSourceReaderFromURL(name, NULL, &reader));
    CHECK(!IMFSourceReader_GetNativeMediaType(reader, VIDEO, 0, &type));
    CHECK(!IMFMediaType_GetUINT64(type, &MF_MT_FRAME_SIZE, &value));
    CHECK(value == ((UINT64)WIDTH << 32 | HEIGHT));
    CHECK(!IMFMediaType_GetUINT64(type, &MF_MT_FRAME_RATE, &value));
    CHECK(value == ((UINT64)30000 << 32 | 1001));
    CHECK(!MFGetStrideForBitmapInfoHeader(MFVideoFormat_RGB24.Data1, WIDTH, &stride));
    CHECK(stride == -PITCH);
    CHECK(!MFCalculateImageSize(&MFVideoFormat_RGB24, WIDTH, HEIGHT, &image_size));
    CHECK(image_size == FRAME_BYTES);
    IMFMediaType_Release(type);
    for (unsigned f = 0; f < VIDEO_FRAMES; ++f) {
        CHECK(!IMFSourceReader_ReadSample(reader, VIDEO, 0, NULL, &flags, &time, &sample));
        CHECK(!flags && sample && time == VTIME(f));
        CHECK(!IMFSample_GetSampleDuration(sample, &duration) && time + duration == VTIME(f + 1));
        CHECK(!IMFSample_ConvertToContiguousBuffer(sample, &buffer));
        CHECK(!IMFMediaBuffer_Lock(buffer, &data, NULL, &size) && size == FRAME_BYTES);
        CHECK(!MFCopyImage(&top_down[0][0], WIDTH * 3, data + (HEIGHT - 1) * PITCH,
                           stride, WIDTH * 3, HEIGHT));
        for (unsigned y = 0; y < HEIGHT; ++y) {
            for (unsigned x = 0; x < WIDTH; ++x) {
                CHECK(top_down[y][3 * x] == x + f);
                CHECK(top_down[y][3 * x + 1] == y * 7);
                CHECK(top_down[y][3 * x + 2] == 240 - f * 23);
            }
        }
        CHECK(!IMFMediaBuffer_Unlock(buffer));
        IMFMediaBuffer_Release(buffer);
        IMFSample_Release(sample);
    }
    CHECK(!IMFSourceReader_ReadSample(reader, VIDEO, 0, NULL, &flags, &time, &sample));
    CHECK(!sample && flags == MF_SOURCE_READERF_ENDOFSTREAM);
    CHECK(!MFCreateMediaType(&type));
    CHECK(!IMFMediaType_SetGUID(type, &MF_MT_MAJOR_TYPE, &MFMediaType_Video));
    CHECK(!IMFMediaType_SetGUID(type, &MF_MT_SUBTYPE, &MFVideoFormat_RGB32));
    CHECK(!IMFMediaType_SetUINT32(type, &MF_MT_DEFAULT_STRIDE, WIDTH * 4));
    CHECK(!IMFSourceReader_SetCurrentMediaType(reader, VIDEO, NULL, type));
    IMFMediaType_Release(type);
    position.vt = VT_I8;
    position.hVal.QuadPart = VTIME(5);
    CHECK(!IMFSourceReader_SetCurrentPosition(reader, &zero, &position));
    CHECK(!IMFSourceReader_ReadSample(reader, VIDEO, 0, NULL, &flags, &time, &sample));
    CHECK(!flags && sample && time == VTIME(5));
    CHECK(!IMFSample_ConvertToContiguousBuffer(sample, &buffer));
    CHECK(!IMFMediaBuffer_Lock(buffer, &data, NULL, &size) && size == WIDTH * HEIGHT * 4);
    for (unsigned y = 0; y < HEIGHT; ++y) {
        for (unsigned x = 0; x < WIDTH; ++x) {
            const BYTE *pixel = data + 4 * (WIDTH * y + x);
            CHECK(pixel[0] == x + 5 && pixel[1] == y * 7 && pixel[2] == 125);
        }
    }
    CHECK(!IMFMediaBuffer_Unlock(buffer));
    IMFMediaBuffer_Release(buffer);
    IMFSample_Release(sample);
    IMFSourceReader_Release(reader);
    CHECK(DeleteFileW(name));
    return 0;
}

#pragma pack(push, 1)
static struct {
    uint32_t riff, size, wave, fmt, fmt_size;
    WAVEFORMATEX format;
    uint16_t samples, coefficients;
    int16_t table[14];
    uint32_t fact, fact_size, frames, data, length;
    BYTE payload[36];
} compressed = {
    .riff = AVI_ID('R','I','F','F'), .wave = AVI_ID('W','A','V','E'),
    .fmt = AVI_ID('f','m','t',' '), .fmt_size = 50,
    .format = {WAVE_FORMAT_ADPCM, 0, RATE, 0, 0, 4, 32}, .coefficients = 7,
    .table = {256,0,512,-256,0,0,192,64,240,0,460,-208,392,-232},
    .fact = AVI_ID('f','a','c','t'), .fact_size = 4, .data = AVI_ID('d','a','t','a')
};
#pragma pack(pop)

static unsigned adpcm(unsigned channels) {
    static const BYTE mono[] = {
        0,16,0,200,0,100,0,0x1f,0x78,0x9a,
        3,23,0,125,255,142,255,0x0a,0x44,0xee
    };
    static const BYTE stereo[] = {
        0,1,16,0,24,0,200,0,166,255,100,0,156,255,0x1f,0x78,0x98,0xa4,
        5,6,48,0,150,0,224,252,220,5,24,252,164,6,0x01,0x99,0xa0,0x57
    };
    static const int16_t mono_pcm[] = {
        100,200,216,200,312,8,-790,-2428,-114,-131,-126,-247,-56,85,-63
    };
    static const int16_t stereo_pcm[] = {
        100,-100,200,-90,216,-104,328,-286,62,-972,-484,-902,
        -1000,1700,-800,1500,-625,906,-774,-911,-1500,-2216
    };
    const BYTE *encoded = channels == 1 ? mono : stereo;
    const int16_t *pcm = channels == 1 ? mono_pcm : stereo_pcm;
    const unsigned block = channels == 1 ? sizeof(mono)/2 : sizeof(stereo)/2;
    const unsigned samples = 2 * block / channels - 12;
    const unsigned frames = 2 * samples - 1;
    const DWORD bytes = sizeof(compressed) - sizeof(compressed.payload) + 2 * block;
    DWORD written, flags, length;
    WAVEFORMATEX *format;
    UINT32 size;
    BOOL is_compressed;
    IMFSourceReader *reader;
    IMFMediaType *type;
    PROPVARIANT value = {0};
    compressed.size = bytes - 8;
    compressed.format.nChannels = channels;
    compressed.format.nBlockAlign = block;
    compressed.format.nAvgBytesPerSec = RATE * block / samples;
    compressed.samples = samples;
    compressed.frames = frames;
    compressed.length = 2 * block;
    for (unsigned i = 0; i < compressed.length; ++i) compressed.payload[i] = encoded[i];
    HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL);
    CHECK(file != INVALID_HANDLE_VALUE);
    CHECK(WriteFile(file, &compressed, bytes, &written, NULL) && written == bytes);
    CHECK(CloseHandle(file));
    CHECK(!MFCreateSourceReaderFromURL(path, NULL, &reader));
    CHECK(!IMFSourceReader_GetPresentationAttribute(reader, MF_SOURCE_READER_MEDIASOURCE,
              &MF_PD_DURATION, &value));
    CHECK(value.vt == VT_UI8 && value.uhVal.QuadPart == (UINT64)TICKS(frames));
    CHECK(!PropVariantClear(&value));
    CHECK(!IMFSourceReader_GetNativeMediaType(reader, AUDIO, 0, &type));
    CHECK(!IMFMediaType_IsCompressedFormat(type, &is_compressed) && is_compressed);
    CHECK(!MFCreateWaveFormatExFromMFMediaType(type, &format, &size, 0));
    CHECK(size == 50 && format->wFormatTag == WAVE_FORMAT_ADPCM && format->cbSize == 32);
    CHECK(format->nChannels == channels && format->nBlockAlign == block);
    CoTaskMemFree(format);
    IMFMediaType_Release(type);
    for (unsigned pass = 0; pass < 2; ++pass) {
        unsigned frame = pass ? samples + 2 : 0;
        CHECK(!MFCreateMediaType(&type));
        CHECK(!IMFMediaType_SetGUID(type, &MF_MT_MAJOR_TYPE, &MFMediaType_Audio));
        CHECK(!IMFMediaType_SetGUID(type, &MF_MT_SUBTYPE, pass ? &MFAudioFormat_Float : &MFAudioFormat_PCM));
        CHECK(!IMFSourceReader_SetCurrentMediaType(reader, AUDIO, NULL, type));
        IMFMediaType_Release(type);
        value.vt = VT_I8;
        value.hVal.QuadPart = TICKS(frame);
        CHECK(!IMFSourceReader_SetCurrentPosition(reader, &zero, &value));
        for (;;) {
            IMFSample *sample;
            IMFMediaBuffer *buffer;
            LONGLONG time, duration;
            BYTE *data;
            CHECK(!IMFSourceReader_ReadSample(reader, AUDIO, 0, NULL, &flags, &time, &sample));
            if (flags == MF_SOURCE_READERF_ENDOFSTREAM) {
                CHECK(!sample && frame == frames);
                break;
            }
            CHECK(!flags && sample && time == TICKS(frame));
            CHECK(!IMFSample_GetSampleDuration(sample, &duration));
            CHECK(!IMFSample_ConvertToContiguousBuffer(sample, &buffer));
            IMFSample_Release(sample);
            CHECK(!IMFMediaBuffer_Lock(buffer, &data, NULL, &length));
            unsigned stride = channels * (pass ? 4 : 2);
            CHECK(length && !(length % stride) && length / stride <= frames - frame);
            for (unsigned i = 0; i < length / stride * channels; ++i) {
                int16_t expected = pcm[frame * channels + i];
                if (pass) CHECK(((float *)data)[i] == expected / 32768.f);
                else CHECK(((int16_t *)data)[i] == expected);
            }
            frame += length / stride;
            CHECK(time + duration == TICKS(frame));
            CHECK(!IMFMediaBuffer_Unlock(buffer));
            IMFMediaBuffer_Release(buffer);
        }
    }
    IMFSourceReader_Release(reader);
    CHECK(DeleteFileW(path));
    return 0;
}

uint64_t entry(void) {
    IMFAttributes *attrs;
    IMFSample *sample;
    IMFMediaBuffer *buf;
    IMFSourceReader *reader;
    IMFMediaType *type;
    IMFByteStream *stream;
    IMFSourceResolver *resolver;
    IUnknown *source;
    PROPVARIANT variant = {0};
    DWORD actual, flags, count, len, capacity;
    UINT32 value;
    LONGLONG time, duration;
    BYTE *data;
    double gain;
    BOOL selected;
    WAVEFORMATEX *format;
    MF_OBJECT_TYPE kind;
    CHECK(!CoInitializeEx(NULL, COINIT_MULTITHREADED));
    CHECK(MFStartup(0, 0) == MF_E_BAD_STARTUP_VERSION);
    CHECK(!MFStartup(MF_VERSION, MFSTARTUP_LITE));
    CHECK(!MFCreateAttributes(&attrs, 2));
    CHECK(!IMFAttributes_SetDouble(attrs, &zero, -0.125));
    CHECK(!IMFAttributes_GetDouble(attrs, &zero, &gain) && gain == -0.125);
    CHECK(!IMFAttributes_DeleteAllItems(attrs));

    for (unsigned i = 0; i < FRAMES; ++i) {
        int16_t x = (int16_t)(((i % 147) - 73) * 420);
        wav.pcm[i][0] = x;
        wav.pcm[i][1] = -x;
    }
    HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL);
    CHECK(file != INVALID_HANDLE_VALUE);
    CHECK(WriteFile(file, &wav, sizeof(wav), &count, NULL) && count == sizeof(wav));
    CHECK(CloseHandle(file));

    CHECK(!MFCreateSourceReaderFromURL(path, attrs, &reader));
    IMFAttributes_Release(attrs);
    CHECK(!IMFSourceReader_GetPresentationAttribute(reader, MF_SOURCE_READER_MEDIASOURCE,
              &MF_PD_DURATION, &variant));
    CHECK(variant.vt == VT_UI8 && variant.uhVal.QuadPart == TICKS(FRAMES));
    CHECK(!PropVariantClear(&variant));
    CHECK(!IMFSourceReader_GetNativeMediaType(reader, AUDIO, 0, &type));
    CHECK(!IMFMediaType_GetUINT32(type, &MF_MT_AUDIO_SAMPLES_PER_SECOND, &value) && value == RATE);
    CHECK(!MFCreateWaveFormatExFromMFMediaType(type, &format, &value, 0));
    CHECK(value == sizeof(WAVEFORMATEX) && format->wFormatTag == WAVE_FORMAT_PCM &&
          format->nChannels == 2 && format->nSamplesPerSec == RATE &&
          format->wBitsPerSample == 16 && format->nBlockAlign == 4);
    CoTaskMemFree(format);
    IMFMediaType_Release(type);
    CHECK(!IMFSourceReader_SetStreamSelection(reader, MF_SOURCE_READER_ALL_STREAMS, FALSE));
    CHECK(!IMFSourceReader_GetStreamSelection(reader, AUDIO, &selected) && !selected);
    CHECK(!IMFSourceReader_SetStreamSelection(reader, AUDIO, TRUE));

    unsigned frame = 0;
    for (;;) {
        CHECK(!IMFSourceReader_ReadSample(reader, MF_SOURCE_READER_ANY_STREAM, 0,
                                          &actual, &flags, &time, &sample));
        CHECK(!actual);
        if (flags == MF_SOURCE_READERF_ENDOFSTREAM) {
            CHECK(!sample && frame == FRAMES);
            break;
        }
        CHECK(!flags && sample && time == TICKS(frame));
        CHECK(!IMFSample_GetSampleTime(sample, &duration) && duration == time);
        CHECK(!IMFSample_GetSampleDuration(sample, &duration));
        CHECK(!IMFSample_ConvertToContiguousBuffer(sample, &buf));
        IMFSample_Release(sample);
        CHECK(!IMFMediaBuffer_Lock(buf, &data, &capacity, &len));
        CHECK(len && !(len % 4) && len <= capacity && frame + len / 4 <= FRAMES);
        for (unsigned i = 0; i < len / 4; ++i, ++frame) {
            CHECK(((int16_t *)data)[2 * i] == wav.pcm[frame][0]);
            CHECK(((int16_t *)data)[2 * i + 1] == wav.pcm[frame][1]);
        }
        CHECK(time + duration == TICKS(frame));
        CHECK(!IMFMediaBuffer_Unlock(buf));
        IMFMediaBuffer_Release(buf);
    }
    CHECK(!IMFSourceReader_Flush(reader, AUDIO));
    CHECK(!MFCreateMediaType(&type));
    CHECK(!IMFMediaType_SetGUID(type, &MF_MT_MAJOR_TYPE, &MFMediaType_Audio));
    CHECK(!IMFMediaType_SetGUID(type, &MF_MT_SUBTYPE, &MFAudioFormat_Float));
    CHECK(!IMFSourceReader_SetCurrentMediaType(reader, AUDIO, NULL, type));
    IMFMediaType_Release(type);
    variant.vt = VT_I8;
    variant.hVal.QuadPart = TICKS(12345);
    CHECK(!IMFSourceReader_SetCurrentPosition(reader, &zero, &variant));
    CHECK(!IMFSourceReader_ReadSample(reader, AUDIO, 0, NULL, &flags, &time, &sample));
    CHECK(!flags && sample && time == TICKS(12345));
    CHECK(!IMFSample_GetBufferByIndex(sample, 0, &buf));
    CHECK(!IMFMediaBuffer_Lock(buf, &data, NULL, &len));
    CHECK(len >= 8 && ((float *)data)[0] == wav.pcm[12345][0] / 32768.f);
    CHECK(((float *)data)[1] == wav.pcm[12345][1] / 32768.f);
    CHECK(!IMFMediaBuffer_Unlock(buf));
    IMFMediaBuffer_Release(buf);
    CHECK(!IMFSample_Release(sample));
    const DWORD streams[] = {AUDIO, MF_SOURCE_READER_ANY_STREAM};
    for (unsigned s = 0; s < 2; ++s) {
        variant.hVal.QuadPart = 0;
        CHECK(!IMFSourceReader_SetCurrentPosition(reader, &zero, &variant));
        IMFSample *first = NULL;
        for (unsigned i = 0; i < 10; ++i) {
            CHECK(!IMFSourceReader_ReadSample(reader, streams[s], 0, &actual, &flags, &time, &sample));
            CHECK(!actual && !flags && sample);
            if (!i) first = sample;
            else CHECK(!IMFSample_Release(sample));
        }
        CHECK(IMFSample_AddRef(first) == 2);
        CHECK(IMFSample_Release(first) == 1);
        CHECK(!IMFSample_Release(first));
    }
    IMFSourceReader_Release(reader);

    CHECK(!MFCreateFile(MF_ACCESSMODE_READ, MF_OPENMODE_FAIL_IF_NOT_EXIST, MF_FILEFLAGS_NONE,
                        path, &stream));
    CHECK(!MFCreateSourceReaderFromByteStream(stream, NULL, &reader));
    IMFSourceReader_Release(reader);
    CHECK(!MFCreateSourceResolver(&resolver));
    CHECK(!IMFSourceResolver_CreateObjectFromByteStream(resolver, stream, path,
              MF_RESOLUTION_MEDIASOURCE, NULL, &kind, &source) && kind == MF_OBJECT_MEDIASOURCE);
    IMFSourceResolver_Release(resolver);
    IMFByteStream_Release(stream);
    CHECK(!MFCreateSourceReaderFromMediaSource((IMFMediaSource *)source, NULL, &reader));
    CHECK(!IMFSourceReader_ReadSample(reader, AUDIO, 0, NULL, &flags, &time, &sample));
    CHECK(!flags && sample && !time);
    IMFSample_Release(sample);
    IMFSourceReader_Release(reader);
    CHECK(!MFShutdownObject(source));
    IUnknown_Release(source);
    CHECK(DeleteFileW(path));
    unsigned result = adpcm(1);
    if (result) return result;
    result = adpcm(2);
    if (result) return result;
    result = video();
    if (result) return result;
    CHECK(!MFShutdown());
    CoUninitialize();
    return 0x4d4601;
}
