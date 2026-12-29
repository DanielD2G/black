// Launch a local Vulkan producer. Receive IOSurfaces, optionally checking out
// the actual shared pixels for tests. "-" consumes frames without CPU mapping.
#include "../native/iosurface.h"
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/wait.h>
#include <unistd.h>
#include <time.h>
#include <uuid/uuid.h>

static int receive(mach_port_t port, const char *path, int frame) {
    struct { BlackSurfaceMessage message; mach_msg_trailer_t trailer; } packet;
    BlackSurfaceMessage *msg = &packet.message;
    if (mach_msg(&msg->header, MACH_RCV_MSG | MACH_RCV_TIMEOUT, 0, sizeof(packet), port,
                 10000, MACH_PORT_NULL) != MACH_MSG_SUCCESS)
        return 1;
    if (msg->header.msgh_id != BLACK_IMAGE || msg->header.msgh_size != sizeof(*msg) ||
        !(msg->header.msgh_bits & MACH_MSGH_BITS_COMPLEX) || msg->body.msgh_descriptor_count != 1 ||
        msg->surface.type != MACH_MSG_PORT_DESCRIPTOR)
        return 1;
    IOSurfaceRef image = IOSurfaceLookupFromMachPort(msg->surface.name);
    mach_port_deallocate(mach_task_self(), msg->surface.name);
    if (!image)
        return 1;
    if (strcmp(path, "-")) {
        char name[PATH_MAX];
        int len = snprintf(name, sizeof(name), "%s/frame-%d.rgba", path, frame);
        if (len < 0 || (size_t)len >= sizeof(name) || IOSurfaceLock(image, kIOSurfaceLockReadOnly, NULL))
            return 1;
        FILE *file = fopen(name, "wb");
        const uint8_t *row = IOSurfaceGetBaseAddress(image);
        size_t bytes = 4 * IOSurfaceGetWidth(image);
        if (!file || !row || IOSurfaceGetBytesPerRow(image) < bytes)
            return 1;
        for (size_t y = 0; y < IOSurfaceGetHeight(image); ++y) {
            if (fwrite(row, 1, bytes, file) != bytes)
                return 1;
            row += IOSurfaceGetBytesPerRow(image);
        }
        if (fclose(file) || IOSurfaceUnlock(image, kIOSurfaceLockReadOnly, NULL))
            return 1;
    }
    CFRelease(image);
    mach_msg_header_t reply = {.msgh_bits = MACH_MSGH_BITS(MACH_MSG_TYPE_MOVE_SEND_ONCE, 0),
                               .msgh_remote_port = msg->header.msgh_remote_port, .msgh_id = BLACK_RELEASE};
    // A producer may exit as soon as it has queued the final image.
    mach_msg_return_t rc = mach_msg(&reply, MACH_SEND_MSG, sizeof(reply), 0, MACH_PORT_NULL, 0, MACH_PORT_NULL);
    return rc != MACH_MSG_SUCCESS && rc != MACH_SEND_INVALID_DEST;
}

int main(int argc, char **argv) {
    if (argc < 4 || atoi(argv[2]) <= 0) {
        fprintf(stderr, "usage: mac-surface <output-directory|-> <frames> <command> [arguments...]\n");
        return 2;
    }
    uuid_t uuid;
    uuid_string_t suffix;
    uuid_generate_random(uuid);
    uuid_unparse_lower(uuid, suffix);
    name_t name;
    snprintf(name, sizeof(name), "com.danielg.black.surface.%s", suffix);
    mach_port_t port;
    if (bootstrap_check_in(bootstrap_port, name, &port) ||
        setenv("BLACK_LOCAL_GPU", "1", 1) || setenv("BLACK_IOSURFACE", name, 1))
        return 1;
    pid_t child = fork();
    if (child < 0)
        return 1;
    if (!child) {
        execvp(argv[3], argv + 3);
        _exit(127);
    }
    uint64_t start = 0;
    int frames = atoi(argv[2]);
    for (int i = 1; i <= frames; ++i) {
        if (receive(port, argv[1], i)) {
            fprintf(stderr, "failed to receive IOSurface %d\n", i);
            kill(child, SIGTERM);
            waitpid(child, NULL, 0);
            return 1;
        }
        if (i == 1)
            start = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID);
    }
    uint64_t elapsed = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID) - start;
    fprintf(stderr, "surface frames=%d receiver_cpu_ns=%llu\n", frames, (unsigned long long)elapsed);
    int status;
    return waitpid(child, &status, 0) != child || !WIFEXITED(status) || WEXITSTATUS(status) != 0;
}
