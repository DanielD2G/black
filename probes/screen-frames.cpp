// Drive the production receiver with UNIX sockets and a deferred compositor on the Mac.
#include "../android/feedback.h"
#include "../android/frame_message.h"
#include "../android/frame_pacing.h"
#include "../android/shared_input.h"

#include <atomic>
#include <cassert>
#include <cerrno>
#include <cmath>
#include <cstdlib>
#include <cstring>
#include <fcntl.h>
#include <pthread.h>
#include <string>
#include <sys/mman.h>
#include <sys/socket.h>
#include <sys/wait.h>
#include <thread>
#include <unistd.h>
#include <vector>

static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static BlackPad pad;
static bool attached;
static DisplayTiming timing{100000000, 8333333, 165};
static int64_t monotonic_ns() { return timing.vsync + 1000; }
static int share_input() { return open("/dev/null", O_RDONLY); }
static int64_t signaled;
static int64_t signal_time(int fd) {
    assert(fcntl(fd, F_GETFD) >= 0);
    return signaled;
}
static void log_line(const char *, ...) {}
static struct {
    std::vector<Motors> levels;
    Notice notice;

    void vibrate(Motors level) { levels.push_back(level); }
    void show(int fd) { notice.read(fd); }
} player;
static int passed = -1; // The descriptor of the next NOTICE.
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
    float requested;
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
    int64_t desired;
};
static std::vector<ASurfaceTransaction> pending;
static AHardwareBuffer *incoming;
static AHardwareBuffer_Desc extent;

static int recv_packet(int fd, Message *msg, int *fence) {
    *fence = -1;
    auto n = read(fd, msg, sizeof(*msg));
    assert(!n || n == sizeof(*msg));
    if (n && msg->type == NOTICE) *fence = passed;
    return n ? 0 : -EPIPE;
}
static int send_packet(int fd, const Message *msg, int fence) {
    assert(((msg->previous >= 0 && msg->type == COMPLETE) || msg->type == INPUT_READY) == (fence >= 0));
    if (fence >= 0) assert(fcntl(fence, F_GETFD) != -1);
    assert(write(fd, msg, sizeof(*msg)) == sizeof(*msg));
    return 0;
}
static int AHardwareBuffer_recvHandleFromUnixSocket(int, AHardwareBuffer **p) {
    *p = incoming++;
    return 0;
}
static void AHardwareBuffer_describe(AHardwareBuffer *, AHardwareBuffer_Desc *d) {
    *d = extent;
}
static void AHardwareBuffer_release(AHardwareBuffer *b) { assert(++b->releases == 1); }
static void ASurfaceControl_release(ASurfaceControl *l) { assert(++l->releases == 1); }
static int ASurfaceTransactionStats_getPreviousReleaseFenceFd(ASurfaceTransactionStats *s, ASurfaceControl *l) {
    assert(l == s->layer && !l->releases);
    return s->fd;
}
static int64_t ASurfaceTransactionStats_getLatchTime(ASurfaceTransactionStats *s) { return s->time; }
static int ASurfaceTransactionStats_getPresentFenceFd(ASurfaceTransactionStats *) {
    return open("/dev/null", O_RDONLY);
}
enum { ANATIVEWINDOW_FRAME_RATE_COMPATIBILITY_DEFAULT = 0 };
static void ASurfaceTransaction_setFrameRate(ASurfaceTransaction *, ASurfaceControl *l, float hz, int) {
    l->requested = hz;
}
static void ASurfaceTransaction_setDesiredPresentTime(ASurfaceTransaction *t, int64_t time) {
    t->desired = time;
}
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
enum { ASURFACE_TRANSACTION_TRANSPARENCY_OPAQUE = 2 };
static void ASurfaceTransaction_setBufferTransparency(ASurfaceTransaction *, ASurfaceControl *, int) {}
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

static Message heard;
static void hear_scaler(const Message &msg) { heard = msg; }
#include "../android/frame_session.h"

struct Producer {
    ASurfaceControl layer{};
    AHardwareBuffer buffers[2];
    int peer, fd;
    Session *session;

    Producer(unsigned marker, int w, int h, bool local = false) : buffers{{marker, 0}, {marker + 1, 0}} {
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
        extent = {local ? 1920u : 4u, local ? 1080u : 2u, 1, 1, 256};
        if (local) {
            Message m = {INPUT_REQUEST, 0, -1, 1, {}};
            assert(write(peer, &m, sizeof(m)) == sizeof(m));
        }
        if (local) {
            // Before any image, and again between them.
            Message m = black_motor_message(0xffff, 1);
            assert(write(peer, &m, sizeof(m)) == sizeof(m));
            int ends[2];
            assert(!pipe(ends) && write(ends[1], u"Hi", 4) == 4);
            passed = ends[0]; // The other end stays open.
            m = {NOTICE, 0, 0, 0, {}};
            assert(write(peer, &m, sizeof(m)) == sizeof(m));
            const uint32_t render[] = {853, 533}, size[] = {1280, 800};
            m = black_scaler_message(1, 0, render, size);
            assert(write(peer, &m, sizeof(m)) == sizeof(m));
        }
        for (uint8_t type : {REGISTER, PRESENT}) {
            if (local && type == PRESENT) {
                Message m = black_motor_message(0, 0);
                assert(write(peer, &m, sizeof(m)) == sizeof(m));
            }
            for (uint8_t i = 0; i < 2; ++i) {
                // A local EGL window discovers its second buffer only on the
                // next swap. The remote producer still registers both up front.
                if (local && i == 1) {
                    if (type == REGISTER) continue;
                    Message late = {REGISTER, i, -1, 0, {}};
                    assert(write(peer, &late, sizeof(late)) == sizeof(late));
                }
                Message m = {type, i, -1, 0, {}};
                if (local && type == PRESENT)
                    m = black_present_message(i, i ? 0 : 2, i ? 0x200 : 0);
                assert(write(peer, &m, sizeof(m)) == sizeof(m));
            }
        }
        assert(!shutdown(peer, SHUT_WR));
        int starts = 0;
        assert(frames(session, w, h, [&](bool shared) {
            assert(shared == local);
            ++starts;
        }));
        assert(starts == 1);
        assert(pop(CONNECTED, 0).connected == 0);
        if (local) assert(pop(INPUT_READY, TAKES_VIBRATE | TAKES_NOTICE | TAKES_SCALER | TAKES_LATE_REGISTER).connected == 1);
        pop(REGISTERED, 0);
        pop(REGISTERED, 1);
        assert(layer.pixels == std::vector<unsigned>({marker, marker + 1}));
        assert(layer.z == 1 && layer.pressure == !local);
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

static void shared_input() {
    static_assert(sizeof(Message) == 16 && sizeof(BlackPad) == 12);
    auto *input = static_cast<BlackInput *>(mmap(nullptr, sizeof(BlackInput),
        PROT_READ | PROT_WRITE, MAP_ANON | MAP_SHARED, -1, 0));
    assert(input != MAP_FAILED);
    BlackPad expected = {0x3000, -123, 987, 340, -1234, 23, 250};
    input->generation = UINT32_MAX;
    black_input_write(input, 1, &expected);
    assert(input->generation == 0);
    pid_t child = fork();
    assert(child >= 0);
    if (!child) {
        assert(!mprotect(input, sizeof(*input), PROT_READ));
        BlackPad value;
        for (int i = 0; i < 250000; ++i) {
            BlackPad want = black_input_read(input, &value) ? expected : BlackPad{};
            assert(!memcmp(&value, &want, sizeof(value)));
        }
        _exit(0);
    }
    for (int i = 0; i < 250000; ++i)
        black_input_write(input, i & 1, &expected);
    int status;
    assert(waitpid(child, &status, 0) == child && WIFEXITED(status) && !WEXITSTATUS(status));
    BlackPad value;
    assert(black_input_read(input, &value) && !memcmp(&value, &expected, sizeof(value)));
    black_input_write(input, 0, nullptr);
    assert(!black_input_read(input, &value) && !value.buttons && !value.lx && !value.rt);
    // What the player wants of the upscaler goes along, with a controller or without.
    black_input_write(input, BLACK_REPLACES_SCALER, nullptr);
    assert(!black_input_read(input, &value) && black_input_state(input, &value) == BLACK_REPLACES_SCALER);
    black_input_write(input, BLACK_CONNECTED | BLACK_REPLACES_SCALER, &expected);
    assert(black_input_read(input, &value) == 1 && value.buttons == expected.buttons);
    assert(!munmap(input, sizeof(*input)));
}

static void local_frames() {
    Producer local(0x44, 3040, 1904, true);
    uint16_t sizes[4];
    memcpy(sizes, &heard.pad, sizeof(sizes));
    assert(heard.type == SCALER && heard.slot == 1 && !heard.connected && sizes[0] == 853 && sizes[3] == 800);
    assert(player.levels == std::vector<Motors>({{255, 1}, {0, 0}}));
    assert(player.notice.size == 2 && player.notice.text[1] == 'i' && fcntl(passed, F_GETFD) == -1);
    assert(local.layer.sx == local.layer.sy && std::abs(local.layer.sx * 1920 - 3040) < .001);
    assert(std::abs(local.layer.sy * 1080 - 1710) < .001);
    assert(std::abs(local.layer.x) < .001 && std::abs(local.layer.y - 97) < .001);
    assert(local.layer.requested == 165 && pending.front().desired == timing.vsync + timing.period);
    assert(!pending.back().desired && local.session->pacing.mode == PresentMode::Immediate);
    signaled = 0;
    finish(0, -1);
    auto first = local.pop(COMPLETE, 0);
    assert(!first.connected && !first.pad.buttons);
    signaled = 9876543210;
    finish(1, open("/dev/null", O_RDONLY));
    auto second = local.pop(COMPLETE, 1);
    int64_t ns;
    memcpy(&ns, &second.pad, sizeof(ns));
    assert(ns == signaled);
    assert(local.session->fences.sample(-1) == -1); // duplicate signal
    assert(local.session->fences.sample(-1) == -2); // unavailable
    local.retire();
    pending.clear();
    Producer reordered(0x60, 1920, 1080, true);
    finish(1, open("/dev/null", O_RDONLY));
    Message early;
    assert(recv(reordered.peer, &early, sizeof(early), MSG_DONTWAIT) < 0 && errno == EAGAIN);
    finish(0, -1);
    assert(reordered.pop(COMPLETE, 0).previous == -1);
    assert(reordered.pop(COMPLETE, 1).previous == 0);
    reordered.retire();
    pending.clear();

    assert(black_target_fps(nullptr) == 0 && black_target_fps("0") == 0);
    assert(black_target_fps("24") == 24 && black_target_fps("240") == 240);
    assert(black_target_fps("241") == 0 && black_target_fps("120hz") == 0);
    FramePacing adaptive{};
    adaptive.mode = PresentMode::Relaxed;
    DisplayTiming panel{100000000, 6060606, 165};
    int64_t start = adaptive.schedule(1, panel, panel.vsync, 120);
    int64_t last = start;
    for (int i = 1; i <= 120; ++i) {
        int64_t now = start + i * 8333333LL - 1000000;
        panel.vsync = now - now % panel.period;
        last = adaptive.schedule(1, panel, now, 120);
    }
    assert(std::abs(last - start - 1000000000LL) < 100);
    panel.vsync = last + 20000000;
    assert(!adaptive.schedule(1, panel, panel.vsync, 120));
    adaptive.mode = PresentMode::Immediate;
    assert(!adaptive.schedule(0, panel, panel.vsync, 120));

    FramePacing p{};
    p.mode = FramePacing::policy(0, 0);
    assert(p.mode == PresentMode::Mailbox);
    int64_t mailbox = p.schedule(0, timing, monotonic_ns());
    assert(mailbox == p.schedule(0, timing, monotonic_ns() + 500));
    p.mode = FramePacing::policy(2, 0);
    assert(p.mode == PresentMode::Fifo);
    int64_t t = p.schedule(2, timing, monotonic_ns());
    assert(p.schedule(2, timing, monotonic_ns()) == t + 2 * timing.period);
    p.mode = FramePacing::policy(1, 0);
    assert(p.mode == PresentMode::Relaxed);
    assert(!p.schedule(1, timing, monotonic_ns() + 5 * timing.period));
    assert(!p.schedule(1, timing, monotonic_ns() + 20 * timing.period));
}

static void feedback() {
    assert(black_motor_level(0) == 0 && black_motor_level(1) == 1 && black_motor_level(0x8000) == 0x80);
    assert((Motors{0, 1}.mixed()) == 1 && (Motors{255, 255}.mixed()) == 255 && !Motors{}.mixed());
    constexpr int64_t ms = 1000000;
    int64_t now = 5000 * ms;
    Rumble r{};
    assert(r.wait(now) < 0);
    r.wanted = {200, 0};
    assert(!r.wait(now) && r.next(now).low == 200);
    // The effect begins again before it ends, and changes wait for the motor except the last.
    int64_t left = r.wait(now + ms);
    assert(left > 0 && left + ms < Rumble::length);
    assert(!r.wait(now + ms + left));
    r.wanted = {10, 20};
    assert(r.wait(now + ms) == Rumble::gap - ms && !r.wait(now + Rumble::gap));
    r.wanted = {};
    assert(!r.wait(now + ms) && !r.next(now + ms).on() && r.wait(now + 2 * ms) < 0);

    int ends[2];
    assert(!pipe(ends));
    std::u16string text;
    for (int i = 0; i < 60; ++i) text += u"error "; // 360 units
    assert(write(ends[1], text.data(), text.size() * 2) == (ssize_t)text.size() * 2);
    close(ends[1]);
    Notice n;
    n.read(ends[0]);
    assert(fcntl(ends[0], F_GETFD) == -1);
    const uint16_t *piece;
    unsigned total = 0, pieces = 0;
    while (unsigned size = n.next(&piece)) {
        assert(size <= Notice::piece && piece[0] == 'e' && piece[size - 1] != 'e');
        total += size;
        ++pieces;
    }
    assert(pieces == Notice::pieces && total > 300);
    // Neither an empty pipe nor a long word stops the receiver, and no character is cut.
    assert(!pipe(ends));
    n.read(ends[0]);
    close(ends[1]);
    assert(!n.next(&piece));
    n = {{}, 200, 0, 0};
    for (unsigned i = 0; i < 200; ++i) n.text[i] = i & 1 ? 0xd83d : 0xde00;
    n.text[0] = 'x';
    assert(n.next(&piece) == Notice::piece - 1 && n.next(&piece) == Notice::piece);
}

int main() {
    shared_input();
    feedback();
    local_frames();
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
