#ifndef BLACK_PRESENTER_H
#define BLACK_PRESENTER_H

#include <android/hardware_buffer.h>
#include "frame_types.h"
#include <sys/types.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct BlackPresenter BlackPresenter;

typedef struct {
    int shown;
    int released; // Previous slot, or -1 on the first frame.
    int release_fd; // Owned. Wait on or import this fence before reusing released.
    BlackPad pad;
    int connected;
    int64_t present_ns;
} BlackFrame;

// One render thread per connection. Errors are negative errno, or NULL and errno on open.
BlackPresenter *black_present_open(uid_t app_uid);
// Game process only. Accept the Binder endpoint and negotiate shared input.
BlackPresenter *black_present_open_local(void);
int black_present_register(BlackPresenter *p, unsigned slot, AHardwareBuffer *buffer);
// Whether the display takes images of another size once it has some.
int black_present_resizable(const BlackPresenter *p);
// Forgets every slot, so that they can be registered again. All frames must have
// completed. The last one stays on screen until the next.
int black_present_resize(BlackPresenter *p);
// Borrows acquire_fd, or -1 when rendering is complete.
int black_present_submit(BlackPresenter *p, unsigned slot, int acquire_fd);
int black_present_submit_policy(BlackPresenter *p, unsigned slot, int acquire_fd,
                                uint32_t sync_interval, uint32_t flags);
int black_present_input(BlackPresenter *p, BlackPad *pad);
// May be called concurrently with teardown. -1 means there is no local session.
int black_local_input(BlackPad *pad);
int black_present_wait(BlackPresenter *p, BlackFrame *frame, int timeout_ms);
void black_present_close(BlackPresenter *p);

#ifdef __cplusplus
}
#endif
#endif
