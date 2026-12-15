#define COBJMACROS
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <dshow.h>
#include <stdint.h>

#define CHECK(x) do { if (!(x)) return __LINE__; } while (0)
#define WIDTH 13
#define HEIGHT 5
#define PITCH 40
#define BYTES (HEIGHT * PITCH)
#define FRAMES 17
#define TICKS(n) ((LONGLONG)(n) * 400000)
#define AVI_ID(a,b,c,d) ((a) | (b) << 8 | (c) << 16 | (d) << 24)

static const WCHAR path[] = L"black-directshow.avi";
static struct {
    uint32_t header[56];
    struct {
        uint32_t id, size;
        BYTE rows[HEIGHT][PITCH];
    } frames[FRAMES];
} avi = { .header = {
    AVI_ID('R','I','F','F'), sizeof(avi) - 8, AVI_ID('A','V','I',' '),
    AVI_ID('L','I','S','T'), 192, AVI_ID('h','d','r','l'),
    AVI_ID('a','v','i','h'), 56, 40000, BYTES * 25, 0, 0, FRAMES, 0, 1,
    BYTES, WIDTH, HEIGHT, 0, 0, 0, 0,
    AVI_ID('L','I','S','T'), 116, AVI_ID('s','t','r','l'),
    AVI_ID('s','t','r','h'), 56, AVI_ID('v','i','d','s'), AVI_ID('D','I','B',' '),
    0, 0, 0, 1, 25, 0, FRAMES, BYTES, 0xffffffff, 0, 0, WIDTH | HEIGHT << 16,
    AVI_ID('s','t','r','f'), 40, 40, WIDTH, HEIGHT, 1 | 24 << 16, 0, BYTES, 0, 0, 0, 0,
    AVI_ID('L','I','S','T'), 4 + FRAMES * (8 + BYTES), AVI_ID('m','o','v','i')
}};

static struct {
    BITMAPINFOHEADER header;
    BYTE pixels[HEIGHT][PITCH];
} image;

static BOOL matches(unsigned f) {
    if (image.header.biSize != sizeof(BITMAPINFOHEADER) || image.header.biPlanes != 1 ||
        image.header.biWidth != WIDTH || image.header.biHeight != HEIGHT ||
        image.header.biBitCount != 24 || image.header.biSizeImage != BYTES ||
        image.header.biCompression != BI_RGB) return FALSE;
    for (unsigned y = 0; y < HEIGHT; ++y) {
        const BYTE *row = image.pixels[HEIGHT - y - 1];
        for (unsigned x = 0; x < WIDTH; ++x) {
            if (row[3 * x] != 9 * f || row[3 * x + 1] != 11 * x || row[3 * x + 2] != y + f)
                return FALSE;
        }
        if (row[PITCH - 1] != 0xb7) return FALSE;
    }
    return TRUE;
}

uint64_t entry(void) {
    IGraphBuilder *graph;
    IMediaControl *control;
    IMediaSeeking *seeking;
    IMediaPosition *position;
    IMediaFilter *filter;
    IBasicVideo *video;
    IReferenceClock *clock;
    IUnknown *identity;
    LONG width, height, size;
    LONGLONG start, stop, duration;
    REFTIME seconds;
    OAFilterState state;
    DWORD written, caps;

    for (unsigned f = 0; f < FRAMES; ++f) {
        avi.frames[f].id = AVI_ID('0','0','d','b');
        avi.frames[f].size = BYTES;
        for (unsigned y = 0; y < HEIGHT; ++y) {
            BYTE *row = avi.frames[f].rows[HEIGHT - y - 1];
            for (unsigned x = 0; x < WIDTH; ++x) {
                row[3 * x] = 9 * f;
                row[3 * x + 1] = 11 * x;
                row[3 * x + 2] = y + f;
            }
            row[PITCH - 1] = 0xb7;
        }
    }
    HANDLE file = CreateFileW(path, GENERIC_WRITE, 0, NULL, CREATE_NEW, 0, NULL);
    CHECK(file != INVALID_HANDLE_VALUE);
    CHECK(WriteFile(file, &avi, sizeof(avi), &written, NULL) && written == sizeof(avi));
    CHECK(CloseHandle(file));
    CHECK(!CoInitializeEx(NULL, COINIT_MULTITHREADED));
    CHECK(!CoCreateInstance(&CLSID_FilterGraph, NULL, CLSCTX_INPROC_SERVER, &IID_IGraphBuilder,
                            (void **)&graph));
    CHECK(!IGraphBuilder_QueryInterface(graph, &IID_IMediaControl, (void **)&control));
    CHECK(!IGraphBuilder_QueryInterface(graph, &IID_IMediaSeeking, (void **)&seeking));
    CHECK(!IGraphBuilder_QueryInterface(graph, &IID_IMediaPosition, (void **)&position));
    CHECK(!IGraphBuilder_QueryInterface(graph, &IID_IBasicVideo, (void **)&video));
    CHECK(!IGraphBuilder_QueryInterface(graph, &IID_IMediaFilter, (void **)&filter));
    CHECK(!IMediaControl_QueryInterface(control, &IID_IUnknown, (void **)&identity));
    IUnknown_Release(identity);
    CHECK(!IGraphBuilder_SetDefaultSyncSource(graph));
    CHECK(!IMediaFilter_GetSyncSource(filter, &clock) && clock);
    CHECK(SUCCEEDED(IReferenceClock_GetTime(clock, &start)));
    CHECK(SUCCEEDED(IReferenceClock_GetTime(clock, &stop)) && start <= stop);
    IReferenceClock_Release(clock);
    CHECK(!IGraphBuilder_RenderFile(graph, path, NULL));
    CHECK(!IMediaSeeking_GetDuration(seeking, &duration) && duration == TICKS(FRAMES));
    CHECK(!IMediaSeeking_GetAvailable(seeking, &start, &stop) && !start && stop == duration);
    CHECK(!IMediaSeeking_GetCapabilities(seeking, &caps) && (caps & AM_SEEKING_CanSeekAbsolute));
    CHECK(!IMediaSeeking_IsFormatSupported(seeking, &TIME_FORMAT_MEDIA_TIME));
    CHECK(!IMediaPosition_get_Duration(position, &seconds) && seconds == 0.68);
    CHECK(!IBasicVideo_GetVideoSize(video, &width, &height) && width == WIDTH && height == HEIGHT);
    CHECK(!IBasicVideo_GetCurrentImage(video, &size, NULL) && size == sizeof(image));
    CHECK(IBasicVideo_GetCurrentImage(video, &size, (LONG *)&image) == VFW_E_NOT_PAUSED);
    CHECK(!IMediaControl_Pause(control));
    CHECK(!IMediaControl_GetState(control, 0, &state) && state == State_Paused);
    CHECK(IMediaControl_Run(control) == E_NOTIMPL);
    CHECK(!IBasicVideo_GetCurrentImage(video, &size, (LONG *)&image) && matches(0));
    for (unsigned i = 0; i < FRAMES; ++i) {
        unsigned f = (i * 7) % FRAMES;
        start = TICKS(f);
        CHECK(!IMediaSeeking_SetPositions(seeking, &start,
                AM_SEEKING_AbsolutePositioning | AM_SEEKING_ReturnTime, NULL, AM_SEEKING_NoPositioning));
        CHECK(!IMediaSeeking_GetPositions(seeking, &start, &stop) && start == TICKS(f) && stop == duration);
        CHECK(!IBasicVideo_GetCurrentImage(video, &size, (LONG *)&image) && matches(f));
    }
    CHECK(!IMediaPosition_put_CurrentPosition(position, 0.32));
    CHECK(!IBasicVideo_GetCurrentImage(video, &size, (LONG *)&image) && matches(8));
    start = -TICKS(3);
    stop = TICKS(4);
    CHECK(!IMediaSeeking_SetPositions(seeking, &start, AM_SEEKING_RelativePositioning,
                                      &stop, AM_SEEKING_IncrementalPositioning));
    CHECK(!IMediaSeeking_GetPositions(seeking, &start, &stop) && start == TICKS(5) && stop == TICKS(9));
    CHECK(!IBasicVideo_GetCurrentImage(video, &size, (LONG *)&image) && matches(5));
    CHECK(!IMediaControl_Stop(control));
    CHECK(!IMediaControl_GetState(control, 0, &state) && state == State_Stopped);
    IMediaFilter_Release(filter);
    IBasicVideo_Release(video);
    IMediaPosition_Release(position);
    IMediaSeeking_Release(seeking);
    IMediaControl_Release(control);
    CHECK(!IGraphBuilder_Release(graph));
    CoUninitialize();
    CHECK(DeleteFileW(path));
    return 0x44534857;
}
