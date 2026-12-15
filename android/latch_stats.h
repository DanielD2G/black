#pragma once
#include <stdint.h>

struct LatchWindow {
    int64_t duration, longest;
    unsigned intervals;
    double fps() const { return intervals * 1e9 / duration; }
};

struct LatchStats {
    static constexpr unsigned limit = 4096;
    static constexpr int64_t step = 250000;
    int64_t first, last, since, longest, peak;
    unsigned intervals, previous, bins[limit + 1];

    LatchWindow add(int64_t latch) {
        if (latch <= last)
            return {};
        if (!last) {
            first = since = last = latch;
            return {};
        }
        int64_t dt = latch - last;
        last = latch;
        ++bins[dt > step * limit ? limit : (dt - 1) / step];
        ++intervals;
        if (dt > peak) peak = dt;
        if (dt > longest) longest = dt;
        if (last - since < 5000000000LL)
            return {};
        LatchWindow window{last - since, peak, intervals - previous};
        previous = intervals;
        since = last;
        peak = 0;
        return window;
    }

    double percentile_ms(unsigned percent) const {
        uint64_t target = ((uint64_t)intervals * percent + 99) / 100;
        for (unsigned i = 0; i < limit; ++i) {
            if (target <= bins[i])
                return (i + 1) * .25;
            target -= bins[i];
        }
        return -1; // Beyond the histogram range.
    }
};
