#pragma once
#include "../native/presenter.h"

#include <errno.h>
#include <stddef.h>
#include <stdio.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

#include "frame_message.h"

static inline int channel(uid_t uid, int server) {
    struct sockaddr_un addr = {};
    addr.sun_family = AF_UNIX;
    int n = snprintf(addr.sun_path + 1, sizeof(addr.sun_path) - 1, "droiddeck.black.v1.%u", uid);
    socklen_t len = offsetof(struct sockaddr_un, sun_path) + 1 + n;
    int fd = socket(AF_UNIX, SOCK_SEQPACKET | SOCK_CLOEXEC, 0);
    if (fd < 0)
        return -1;
    int rc = server ? bind(fd, (struct sockaddr *)&addr, len)
                    : connect(fd, (struct sockaddr *)&addr, len);
    if (!rc && (!server || !listen(fd, 4)))
        return fd;
    int saved = errno;
    close(fd);
    errno = saved;
    return -1;
}

static inline int peer_uid(int fd) {
    struct ucred cred;
    socklen_t len = sizeof(cred);
    if (getsockopt(fd, SOL_SOCKET, SO_PEERCRED, &cred, &len) || len != sizeof(cred))
        return -1;
    return (int)cred.uid;
}

static inline int send_packet(int fd, const Message *msg, int fence) {
    struct iovec data = {(void *)msg, sizeof(*msg)};
    struct msghdr hdr = {};
    hdr.msg_iov = &data;
    hdr.msg_iovlen = 1;
    union { struct cmsghdr align; char bytes[CMSG_SPACE(sizeof(int))]; } aux = {};
    if (fence >= 0) {
        hdr.msg_control = aux.bytes;
        hdr.msg_controllen = sizeof(aux.bytes);
        struct cmsghdr *c = CMSG_FIRSTHDR(&hdr);
        c->cmsg_level = SOL_SOCKET;
        c->cmsg_type = SCM_RIGHTS;
        c->cmsg_len = CMSG_LEN(sizeof(int));
        memcpy(CMSG_DATA(c), &fence, sizeof(fence));
    }
    ssize_t n = TEMP_FAILURE_RETRY(sendmsg(fd, &hdr, MSG_NOSIGNAL | MSG_DONTWAIT));
    return n == sizeof(*msg) ? 0 : n < 0 ? -errno : -EIO;
}

static inline int recv_packet(int fd, Message *msg, int *fence) {
    union { struct cmsghdr align; char bytes[CMSG_SPACE(sizeof(int))]; } aux;
    struct iovec data = {msg, sizeof(*msg)};
    struct msghdr hdr = {};
    hdr.msg_iov = &data;
    hdr.msg_iovlen = 1;
    hdr.msg_control = aux.bytes;
    hdr.msg_controllen = sizeof(aux.bytes);
    ssize_t n = TEMP_FAILURE_RETRY(recvmsg(fd, &hdr, MSG_CMSG_CLOEXEC));
    *fence = -1;
    if (n < 0)
        return -errno;
    int bad = n != sizeof(*msg) || (hdr.msg_flags & (MSG_TRUNC | MSG_CTRUNC));
    for (struct cmsghdr *c = CMSG_FIRSTHDR(&hdr); c; c = CMSG_NXTHDR(&hdr, c)) {
        if (c->cmsg_level != SOL_SOCKET || c->cmsg_type != SCM_RIGHTS) {
            bad = 1;
            continue;
        }
        size_t count = (c->cmsg_len - CMSG_LEN(0)) / sizeof(int);
        for (size_t i = 0; i < count; ++i) {
            int f;
            memcpy(&f, CMSG_DATA(c) + i * sizeof(int), sizeof(f));
            if (*fence < 0)
                *fence = f;
            else {
                close(f);
                bad = 1;
            }
        }
    }
    if (!bad)
        return 0;
    if (*fence >= 0)
        close(*fence);
    *fence = -1;
    return n ? -EPROTO : -EPIPE;
}
