#pragma once
// What a game tells the player besides its frames: the motors of the controller and short notices.
#include <errno.h>
#include <fcntl.h>
#include <stdint.h>
#include <unistd.h>

struct Motors {
    uint8_t low, high;

    bool on() const { return low || high; }
    bool operator==(const Motors &) const = default;

    // One strength for a device that cannot tell the heavy motor from the light one.
    int mixed() const {
        int level = (low * 6 + high * 4 + 5) / 10;
        return level || !on() ? level : 1;
    }
};

// Every effect of Android has an end, so a level that lasts begins again before it.
struct Rumble {
    static constexpr int64_t length = 10000000000, renewal = 9000000000;
    // A game may move its motors every frame. No motor follows changes closer than this.
    static constexpr int64_t gap = 20000000;

    Motors wanted, playing;
    int64_t started;

    // Nanoseconds until the next effect. Negative if nothing changes without a new level.
    int64_t wait(int64_t now) const {
        bool same = wanted == playing;
        if (same && !playing.on()) return -1;
        if (!wanted.on()) return 0;
        int64_t left = started ? started + (same ? renewal : gap) - now : 0;
        return left > 0 ? left : 0;
    }

    Motors next(int64_t now) {
        started = now;
        return playing = wanted;
    }
};

// A notice in UTF-16, which Android shows in pieces because it cuts each one after two lines.
struct Notice {
    static constexpr unsigned capacity = 512, piece = 90, pieces = 4;
    uint16_t text[capacity];
    unsigned size, shown, count;

    // Takes the descriptor. The sender wrote everything before passing it, so one read is enough
    // and a sender that keeps the other end open does not hold up the frames.
    void read(int fd) {
        size = shown = count = 0;
        int flags = fcntl(fd, F_GETFL);
        if (flags >= 0 && !fcntl(fd, F_SETFL, flags | O_NONBLOCK)) {
            ssize_t n = ::read(fd, text, sizeof(text));
            if (n > 0) size = (unsigned)n / sizeof(*text);
        }
        close(fd);
    }

    // The next piece, which ends at a space where there is one. Empty after the last.
    unsigned next(const uint16_t **out) {
        while (shown < size && text[shown] == ' ') ++shown;
        *out = text + shown;
        unsigned n = size - shown;
        if (count++ == pieces) n = 0;
        if (n > piece) {
            n = piece;
            while (n > piece / 2 && text[shown + n] != ' ') --n;
            if (text[shown + n] != ' ') n = piece;
            if ((text[shown + n] & 0xfc00) == 0xdc00) --n;
        }
        shown += n;
        return n;
    }
};
