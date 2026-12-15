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
} BlackFrame;

// One render thread per connection. Errors are negative errno, or NULL and errno on open.
BlackPresenter *black_present_open(uid_t app_uid);
int black_present_register(BlackPresenter *p, unsigned slot, AHardwareBuffer *buffer);
// Borrows acquire_fd, or -1 when rendering is complete.
int black_present_submit(BlackPresenter *p, unsigned slot, int acquire_fd);
int black_present_wait(BlackPresenter *p, BlackFrame *frame, int timeout_ms);
void black_present_close(BlackPresenter *p);

#ifdef __cplusplus
}
#endif
#endif
