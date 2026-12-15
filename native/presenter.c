#include "presenter.h"
#include "../android/channel.h"

#include <poll.h>
#include <stdlib.h>
#include <sys/time.h>

struct BlackPresenter {
    int fd;
    unsigned registered, busy;
};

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

BlackPresenter *black_present_open(uid_t uid) {
    if (uid < 10000 || uid > INT32_MAX) {
        errno = EINVAL;
        return NULL;
    }
    int fd = channel(uid, 0);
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
    return p;
}

int black_present_register(BlackPresenter *p, unsigned slot, AHardwareBuffer *buffer) {
    if (!p || !buffer || slot >= BLACK_SLOTS || p->busy || (p->registered & (1u << slot)))
        return -EINVAL;
    Message msg = {.type = REGISTER, .slot = slot};
    int rc = send_packet(p->fd, &msg, -1);
    if (!rc)
        rc = AHardwareBuffer_sendHandleToUnixSocket(buffer, p->fd);
    if (!rc)
        rc = response(p->fd, REGISTERED, slot);
    if (!rc)
        p->registered |= 1u << slot;
    return rc > 0 ? -rc : rc;
}

int black_present_submit(BlackPresenter *p, unsigned slot, int acquire_fd) {
    if (!p || slot >= BLACK_SLOTS || !(p->registered & (1u << slot)) || acquire_fd < -1)
        return -EINVAL;
    if (p->busy & (1u << slot))
        return -EBUSY;
    Message msg = {.type = PRESENT, .slot = slot};
    int rc = send_packet(p->fd, &msg, acquire_fd);
    if (!rc)
        p->busy |= 1u << slot;
    return rc;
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
    *frame = (BlackFrame){msg.slot, prev, fence, msg.pad, msg.connected != 0};
    return 0;
}

void black_present_close(BlackPresenter *p) {
    if (p) {
        close(p->fd);
        free(p);
    }
}
