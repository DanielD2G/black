// Drive the production receiver with UNIX sockets and a deferred compositor on the Mac.
#include "../android/frame_message.h"

#include <atomic>
#include <cassert>
#include <cerrno>
#include <cstdlib>
#include <fcntl.h>
#include <pthread.h>
#include <sys/socket.h>
#include <thread>
#include <unistd.h>
#include <vector>

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static BlackPad pad;
static bool attached;
static void log_line(const char *, ...) {}
#define LOG log_line

struct AHardwareBuffer {
    unsigned pixel, releases;
};
struct AHardwareBuffer_Desc {
    unsigned width, height, layers, format, usage;
};
enum { AHARDWAREBUFFER_FORMAT_R8G8B8A8_UNORM = 1, AHARDWAREBUFFER_USAGE_GPU_SAMPLED_IMAGE = 256 };
struct ASurfaceControl {
    unsigned releases, detachments;
    std::vector<unsigned> pixels;
    float x, y, sx, sy;
    int z;
    bool pressure;
};
struct ASurfaceTransactionStats {
    ASurfaceControl *layer;
    int fd;
    int64_t time;
};
struct ASurfaceTransaction {
    ASurfaceControl *layer;
    AHardwareBuffer *buffer;
    void *context;
    void (*callback)(void *, ASurfaceTransactionStats *);
};
static std::vector<ASurfaceTransaction> pending;
static AHardwareBuffer *incoming;

static int recv_packet(int fd, Message *msg, int *fence) {
    *fence = -1;
    auto n = read(fd, msg, sizeof(*msg));
    assert(!n || n == sizeof(*msg));
    return n ? 0 : -EPIPE;
}
static int send_packet(int fd, const Message *msg, int fence) {
    assert((msg->previous >= 0 && msg->type == COMPLETE) == (fence >= 0));
    if (fence >= 0) assert(fcntl(fence, F_GETFD) != -1);
    assert(write(fd, msg, sizeof(*msg)) == sizeof(*msg));
    return 0;
}
static int AHardwareBuffer_recvHandleFromUnixSocket(int, AHardwareBuffer **p) {
    *p = incoming++;
    return 0;
}
static void AHardwareBuffer_describe(AHardwareBuffer *, AHardwareBuffer_Desc *d) {
    *d = {4, 2, 1, 1, 256};
}
static void AHardwareBuffer_release(AHardwareBuffer *b) { assert(++b->releases == 1); }
static void ASurfaceControl_release(ASurfaceControl *l) { assert(++l->releases == 1); }
static int ASurfaceTransactionStats_getPreviousReleaseFenceFd(ASurfaceTransactionStats *s, ASurfaceControl *l) {
    assert(l == s->layer && !l->releases);
    return s->fd;
}
static int64_t ASurfaceTransactionStats_getLatchTime(ASurfaceTransactionStats *s) { return s->time; }
static ASurfaceTransaction *ASurfaceTransaction_create() { return new ASurfaceTransaction{}; }
static void ASurfaceTransaction_delete(ASurfaceTransaction *t) { delete t; }
static void ASurfaceTransaction_reparent(ASurfaceTransaction *t, ASurfaceControl *l, void *parent) {
    assert(!parent);
    t->layer = l;
}
static void ASurfaceTransaction_setPosition(ASurfaceTransaction *, ASurfaceControl *l, float x, float y) {
    l->x = x;
    l->y = y;
}
static void ASurfaceTransaction_setScale(ASurfaceTransaction *, ASurfaceControl *l, float x, float y) {
    l->sx = x;
    l->sy = y;
}
static void ASurfaceTransaction_setEnableBackPressure(ASurfaceTransaction *, ASurfaceControl *l, bool b) {
    l->pressure = b;
}
static void ASurfaceTransaction_setZOrder(ASurfaceTransaction *, ASurfaceControl *l, int z) { l->z = z; }
static void ASurfaceTransaction_setBuffer(ASurfaceTransaction *t, ASurfaceControl *l, AHardwareBuffer *b, int fd) {
    assert(fd == -1);
    t->layer = l;
    t->buffer = b;
}
static void ASurfaceTransaction_setOnComplete(ASurfaceTransaction *t, void *ctx,
                                              void (*callback)(void *, ASurfaceTransactionStats *)) {
    t->context = ctx;
    t->callback = callback;
}
static void ASurfaceTransaction_apply(ASurfaceTransaction *t) {
    if (t->buffer) {
        t->layer->pixels.push_back(t->buffer->pixel);
        pending.push_back(*t);
    } else {
        assert(!t->layer->releases);
        assert(++t->layer->detachments == 1);
    }
}

#include "../android/frame_session.h"

struct Producer {
    ASurfaceControl layer{};
    AHardwareBuffer buffers[2];
    int peer, fd;
    Session *session;

    Producer(unsigned marker, int w, int h) : buffers{{marker, 0}, {marker + 1, 0}} {
        int pair[2];
        assert(!socketpair(AF_UNIX, SOCK_STREAM, 0, pair));
        fd = pair[0];
        peer = pair[1];
        session = static_cast<Session *>(calloc(1, sizeof(Session)));
        assert(session);
        session->layer = &layer;
        session->fd = fd;
        session->refs = 1;
        incoming = buffers;
        for (uint8_t type : {REGISTER, PRESENT}) {
            for (uint8_t i = 0; i < 2; ++i) {
                Message m = {type, i, -1, 0, {}};
                assert(write(peer, &m, sizeof(m)) == sizeof(m));
            }
        }
        assert(!shutdown(peer, SHUT_WR));
        assert(frames(session, w, h));
        assert(pop(CONNECTED, 0).connected == 0);
        pop(REGISTERED, 0);
        pop(REGISTERED, 1);
        assert(layer.pixels == std::vector<unsigned>({marker, marker + 1}));
        assert(layer.z == 1 && layer.pressure);
    }
    Message pop(int type, int slot) {
        Message m;
        assert(recv(peer, &m, sizeof(m), MSG_DONTWAIT) == sizeof(m));
        assert(m.type == type && m.slot == slot);
        return m;
    }
    void retire() {
        detach(session);
        release(session);
        session = nullptr;
    }
    ~Producer() {
        assert(layer.releases == 1 && layer.detachments == 1);
        for (auto &b : buffers) assert(b.releases == 1);
        Message m;
        assert(recv(peer, &m, sizeof(m), MSG_DONTWAIT) == 0);
        close(peer);
    }
};

static void finish(unsigned i, int fence) {
    auto t = pending.at(i);
    ASurfaceTransactionStats stats{t.layer, fence, (i + 1) * 1000000LL};
    t.callback(t.context, &stats);
}

int main() {
    for (unsigned cycle = 0; cycle < 64; ++cycle) {
        pending.clear();
        Producer old(0xa0, 8, 6);
        assert(old.layer.sx == 2 && old.layer.sy == 2 && !old.layer.x && old.layer.y == 1);
        old.retire();
        assert(!old.layer.releases && !old.buffers[0].releases);
        Producer next(0xb0, 12, 6);
        assert(next.fd != old.fd && pending.size() == 4);
        assert(next.layer.sx == 3 && next.layer.sy == 3 && !next.layer.x && !next.layer.y);
        pad.buttons = 0x1234;
        attached = true;
        int fences[4];
        for (int &fd : fences) {
            fd = open("/dev/null", O_RDONLY);
            assert(fd >= 0);
        }
        std::thread first(finish, 1, fences[1]);
        finish(2, fences[2]);
        auto m = next.pop(COMPLETE, 0);
        assert(m.previous == -1 && m.connected && m.pad.buttons == pad.buttons);
        first.join();
        assert(!old.layer.releases);
        std::thread last(finish, 0, fences[0]);
        finish(3, fences[3]);
        assert(next.pop(COMPLETE, 1).previous == 0);
        last.join();
        assert(old.layer.releases == 1 && !next.layer.releases);
        next.retire();
        for (int fd : fences) assert(fcntl(fd, F_GETFD) == -1 && errno == EBADF);
    }
}
