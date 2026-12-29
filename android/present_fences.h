#pragma once
#include <stdint.h>
#include <unistd.h>

#ifdef __ANDROID__
#include <linux/sync_file.h>
#include <sys/ioctl.h>

// Nonblocking. A merged sync_file signals when the last constituent fence signals.
static int64_t signal_time(int fd) {
    struct sync_fence_info fences[8] = {};
    struct sync_file_info file = {};
    file.num_fences = sizeof(fences) / sizeof(*fences);
    file.sync_fence_info = (uintptr_t)fences;
    if (ioctl(fd, SYNC_IOC_FILE_INFO, &file) || file.status < 0 || !file.num_fences ||
        file.num_fences > sizeof(fences) / sizeof(*fences))
        return -2;
    if (!file.status)
        return 0;
    uint64_t last = 0;
    for (unsigned i = 0; i < file.num_fences; ++i)
        if (fences[i].timestamp_ns > last)
            last = fences[i].timestamp_ns;
    return last && last <= INT64_MAX ? (int64_t)last : -2;
}
#endif

#ifdef __cplusplus
struct PresentFences {
    static constexpr unsigned limit = 8;
    unsigned head, count;
    int fds[limit];
    int64_t last;

    void clear() {
        while (count) {
            int fd = fds[head++ % limit];
            if (fd >= 0) close(fd);
            --count;
        }
    }

    // Return one result per callback, in order. Never block a compositor thread.
    // 0 = pending, -1 = dropped, -2 = no hardware timestamp available.
    int64_t sample(int fd) {
        if (count == limit) {
            clear();
            if (fd >= 0) close(fd);
            return -2;
        }
        fds[(head + count++) % limit] = fd;
        int oldest = fds[head % limit];
        int64_t result = oldest >= 0 ? signal_time(oldest) : -2;
        if (!result) return 0;
        if (oldest >= 0) close(oldest);
        ++head;
        --count;
        if (result > 0) {
            if (result == last) return -1;
            if (result < last) return -2;
            last = result;
        }
        return result;
    }
};
#endif
