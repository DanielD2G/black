#define _GNU_SOURCE // pipe2
#include "presenter.h"
#include "../android/channel.h"
#include "../android/shared_input.h"

#include <android/sharedmem.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdlib.h>
#include "allocations.h"
#include <sys/mman.h>
#include <sys/time.h>

struct BlackPresenter {
    int fd;
    unsigned registered;
    // Feedback can release an older slot while the driver sends a newer one.
    _Atomic unsigned busy;
    int resizable;
    uint8_t takes; // The TAKES_ bits of the display.
    Message motors; // The last one sent.
    BlackInput *input;
};

static pthread_mutex_t input_lock = PTHREAD_MUTEX_INITIALIZER;
static BlackInput *active_input;
// Shares the lock with active_input. A message of any thread must not fall between REGISTER and
// the buffer that follows it, so that pair holds the lock too.
static BlackPresenter *active;

// Opened by the first controller read when it comes before the swapchain.
static BlackPresenter *early;
// Opening may block on the display, and map_input takes input_lock. Serialize
// first use by input and rendering without holding the sampling lock.
static pthread_mutex_t open_lock = PTHREAD_MUTEX_INITIALIZER;
static BlackPresenter *open_presenter(uid_t uid, int local);

static int read_active(BlackPad *pad) {
    pthread_mutex_lock(&input_lock);
    int state = active_input ? black_input_read(active_input, pad) : -1;
    pthread_mutex_unlock(&input_lock);
    return state;
}

static void open_early(void) {
    const char *local = getenv("BLACK_LOCAL_GPU"), *offscreen = getenv("BLACK_OFFSCREEN");
    if (!getenv("BLACK_PRESENT_FD") &&
        (!local || strcmp(local, "1") || (offscreen && !strcmp(offscreen, "1"))))
        return;
    pthread_mutex_lock(&open_lock);
    pthread_mutex_lock(&input_lock);
    int connected = active_input != NULL;
    pthread_mutex_unlock(&input_lock);
    if (!connected)
        early = open_presenter(getuid(), 1);
    pthread_mutex_unlock(&open_lock);
}

// Games look for controllers once at startup, before they create a window. The
// display already knows, whether reached by Binder or the local app socket.
int black_local_input(BlackPad *pad) {
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    int state = read_active(pad);
    if (state >= 0)
        return state;
    pthread_once(&once, open_early);
    return read_active(pad);
}

int black_local_vibrates(void) {
    pthread_mutex_lock(&input_lock);
    int takes = active && active->takes & TAKES_VIBRATE;
    pthread_mutex_unlock(&input_lock);
    return takes;
}

int black_local_vibrate(uint32_t low, uint32_t high) {
    Message msg = black_motor_message(low, high);
    int rc = -ENOTCONN;
    pthread_mutex_lock(&input_lock);
    if (active && active->takes & TAKES_VIBRATE) {
        rc = 0;
        // Many games repeat the same level every frame.
        if (msg.pad.lt != active->motors.pad.lt || msg.pad.rt != active->motors.pad.rt)
            rc = send_packet(active->fd, &msg, -1);
        if (!rc)
            active->motors = msg;
        // A full queue loses this change, but the controller is still there.
        if (rc == -EAGAIN)
            rc = 0;
    }
    pthread_mutex_unlock(&input_lock);
    return rc;
}

int black_local_notice(const uint16_t *text, size_t units) {
    // A program can fail before it reads a controller or creates a window.
    BlackPad pad;
    black_local_input(&pad);
    int ends[2], rc = -ENOTCONN;
    if (pipe2(ends, O_CLOEXEC | O_NONBLOCK))
        return -errno;
    // The text fits in the pipe, so nobody has to read before the write returns.
    size_t size = (units < 512 ? units : 512) * sizeof(*text);
    if (write(ends[1], text, size) != (ssize_t)size)
        rc = -EIO;
    close(ends[1]);
    pthread_mutex_lock(&input_lock);
    if (rc != -EIO && active && active->takes & TAKES_NOTICE)
        rc = send_packet(active->fd, &(Message){.type = NOTICE}, ends[0]);
    pthread_mutex_unlock(&input_lock);
    close(ends[0]);
    return rc;
}

void black_local_scaler(uint32_t library, uint32_t state, const uint32_t *render, const uint32_t *size) {
    const Message msg = black_scaler_message(library, state, render, size);
    pthread_mutex_lock(&input_lock);
    // It hears the same again soon, so a full queue loses nothing.
    if (active && active->takes & TAKES_SCALER)
        send_packet(active->fd, &msg, -1);
    pthread_mutex_unlock(&input_lock);
}

int black_local_replaces_scaler(void) {
    BlackPad pad;
    pthread_mutex_lock(&input_lock);
    uint32_t state = active_input ? black_input_state(active_input, &pad) : 0;
    pthread_mutex_unlock(&input_lock);
    return (state & BLACK_REPLACES_SCALER) != 0;
}

int black_present_input(BlackPresenter *p, BlackPad *pad) {
    return p && p->input ? black_input_read(p->input, pad) : -1;
}

static int map_input(BlackPresenter *p) {
    const char *stats = getenv("BLACK_PRESENT_STATS");
    Message msg = {.type = INPUT_REQUEST, .connected = getenv("BLACK_LOAD_STATS") != NULL ||
                   (stats && !strcmp(stats, "1"))};
    msg.slot = black_target_fps(getenv("BLACK_TARGET_FPS"));
    int fd, rc = send_packet(p->fd, &msg, -1);
    if (rc || (rc = recv_packet(p->fd, &msg, &fd)))
        return rc;
    if (fd < 0)
        return -EPROTO;
    p->resizable = msg.connected;
    p->takes = msg.slot;
    if (msg.type != INPUT_READY || ASharedMemory_getSize(fd) < sizeof(BlackInput)) {
        close(fd);
        return -EPROTO;
    }
    void *input = mmap(NULL, sizeof(BlackInput), PROT_READ, MAP_SHARED, fd, 0);
    rc = input == MAP_FAILED ? -errno : 0;
    close(fd);
    if (rc)
        return rc;
    pthread_mutex_lock(&input_lock);
    p->input = active_input = input;
    active = p;
    pthread_mutex_unlock(&input_lock);
    return 0;
}

static int response(int fd, int type, unsigned slot) {
    Message msg;
    int fence;
    int rc = recv_packet(fd, &msg, &fence);
    if (rc)
        return rc;
    if (fence >= 0)
        close(fence);
    return msg.type == type && msg.slot == slot && fence < 0 ? 0 : -EPROTO;
}

static int number(const char *value) {
    if (!value || !*value || strspn(value, "0123456789") != strlen(value))
        return -1;
    long n = strtol(value, NULL, 10);
    return n > INT32_MAX ? -1 : (int)n;
}

static BlackPresenter *open_presenter(uid_t uid, int local) {
    const char *inherited = local ? getenv("BLACK_PRESENT_FD") : NULL;
    if (local && getenv("BLACK_PRESENT_UID"))
        uid = number(getenv("BLACK_PRESENT_UID"));
    if (uid < 10000 || uid > INT32_MAX) {
        errno = EINVAL;
        return NULL;
    }
    int fd;
    if (inherited) {
        // The provider connected inside the display app and passed this endpoint via Binder.
        // Claim it only once. Its number can be reused by an unrelated file after close.
        static atomic_flag claimed = ATOMIC_FLAG_INIT;
        if (atomic_flag_test_and_set(&claimed)) {
            errno = EBUSY;
            return NULL;
        }
        fd = number(inherited);
        int type;
        socklen_t size = sizeof(type);
        if (fd < 3 || getsockopt(fd, SOL_SOCKET, SO_TYPE, &type, &size) ||
            type != SOCK_SEQPACKET || fcntl(fd, F_SETFD, FD_CLOEXEC)) {
            errno = EINVAL;
            return NULL;
        }
    } else {
        fd = channel(uid, 0);
    }
    if (fd < 0)
        return NULL;
    struct timeval timeout = {.tv_sec = 3};
    int rc = -EACCES;
    if (peer_uid(fd) == (int)uid) {
        if (setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof(timeout)))
            rc = -errno;
        else
            rc = response(fd, CONNECTED, 0);
    }
    BlackPresenter *p = rc ? NULL : calloc(1, sizeof(*p));
    if (!p) {
        close(fd);
        errno = rc ? -rc : ENOMEM;
        return NULL;
    }
    p->fd = fd;
    if (local && (rc = map_input(p))) {
        black_present_close(p);
        errno = -rc;
        return NULL;
    }
    return p;
}

BlackPresenter *black_present_open(uid_t uid) { return open_presenter(uid, 0); }

BlackPresenter *black_present_open_local(void) {
    pthread_mutex_lock(&open_lock);
    BlackPresenter *p = early ? early : open_presenter(getuid(), 1);
    early = NULL;
    pthread_mutex_unlock(&open_lock);
    return p;
}

static int register_image(BlackPresenter *p, unsigned slot, AHardwareBuffer *buffer, unsigned acknowledged) {
    if (!p || !buffer || slot >= BLACK_SLOTS || (p->registered & (1u << slot)))
        return -EINVAL;
    // A registration has a synchronous reply. Never mistake feedback for
    // the reply: only the last acknowledged slot may still be on screen.
    unsigned busy = p->busy;
    if (busy != acknowledged || (busy && !(p->takes & TAKES_LATE_REGISTER)))
        return -EINVAL;
    Message msg = {.type = REGISTER, .slot = slot};
    pthread_mutex_lock(&input_lock);
    int rc = send_packet(p->fd, &msg, -1);
    if (!rc)
        rc = AHardwareBuffer_sendHandleToUnixSocket(buffer, p->fd);
    pthread_mutex_unlock(&input_lock);
    if (!rc)
        rc = response(p->fd, REGISTERED, slot);
    if (!rc)
        p->registered |= 1u << slot;
    return rc > 0 ? -rc : rc;
}

int black_present_register(BlackPresenter *p, unsigned slot, AHardwareBuffer *buffer) {
    return register_image(p, slot, buffer, 0);
}

int black_present_resizable(const BlackPresenter *p) { return p && p->resizable; }

int black_present_resize(BlackPresenter *p) {
    if (!black_present_resizable(p))
        return -EINVAL;
    if (p->busy & (p->busy - 1)) // Only the one on screen has no release yet.
        return -EBUSY;
    Message msg = {.type = RESIZE};
    int rc = send_packet(p->fd, &msg, -1);
    if (!rc)
        rc = response(p->fd, RESIZE, 0);
    if (!rc)
        p->registered = p->busy = 0;
    return rc;
}

static int submit_packet(BlackPresenter *p, unsigned slot, int acquire_fd, Message msg) {
    if (!p || slot >= BLACK_SLOTS || !(p->registered & (1u << slot)) || acquire_fd < -1)
        return -EINVAL;
    if (p->busy & (1u << slot))
        return -EBUSY;
    int rc = send_packet(p->fd, &msg, acquire_fd);
    if (!rc)
        p->busy |= 1u << slot;
    return rc;
}

int black_present_submit(BlackPresenter *p, unsigned slot, int acquire_fd) {
    return submit_packet(p, slot, acquire_fd, (Message){.type = PRESENT, .slot = slot});
}

int black_present_submit_policy(BlackPresenter *p, unsigned slot, int acquire_fd,
                                uint32_t sync_interval, uint32_t flags) {
    if (!p || !p->input || sync_interval > 4)
        return -EINVAL;
    return submit_packet(p, slot, acquire_fd, black_present_message(slot, sync_interval, flags));
}

int black_present_wait(BlackPresenter *p, BlackFrame *frame, int timeout_ms) {
    if (!p || !frame || timeout_ms < -1)
        return -EINVAL;
    struct pollfd in = {.fd = p->fd, .events = POLLIN};
    int rc = TEMP_FAILURE_RETRY(poll(&in, 1, timeout_ms));
    if (rc <= 0)
        return rc ? -errno : -ETIMEDOUT;
    Message msg;
    int fence;
    rc = recv_packet(p->fd, &msg, &fence);
    if (rc)
        return rc;
    int prev = msg.previous;
    if (msg.type != COMPLETE || msg.slot >= BLACK_SLOTS || !(p->busy & (1u << msg.slot)) ||
        prev < -1 || prev >= BLACK_SLOTS || prev == msg.slot ||
        (prev >= 0 ? !(p->busy & (1u << prev)) : fence >= 0)) {
        if (fence >= 0)
            close(fence);
        return -EPROTO;
    }
    if (prev >= 0)
        p->busy &= ~(1u << prev);
    *frame = (BlackFrame){msg.slot, prev, fence, msg.pad, msg.connected != 0, 0};
    if (p->input) {
        memcpy(&frame->present_ns, &msg.pad, sizeof(frame->present_ns));
        frame->connected = black_present_input(p, &frame->pad);
    }
    return 0;
}

void black_present_close(BlackPresenter *p) {
    if (p) {
        if (p->input) {
            pthread_mutex_lock(&input_lock);
            if (active_input == p->input)
                active_input = NULL;
            if (active == p)
                active = NULL;
            pthread_mutex_unlock(&input_lock);
            munmap(p->input, sizeof(BlackInput));
        }
        close(p->fd);
        free(p);
    }
}

#include "bitmap_gl.h"
#include "bitmap.h"
#include "window_gl.h"
