#include "../android/latch_stats.h"
#include <cassert>

int main() {
    LatchStats stats{};
    assert(!stats.add(-1).intervals);
    assert(!stats.add(100).intervals);
    assert(!stats.add(99).intervals);
    assert(!stats.add(100).intervals);
    assert(!stats.intervals);
    for (int i = 1; i <= 99; ++i) {
        assert(!stats.add(100 + i * 50000000LL).intervals);
    }
    auto first = stats.add(5000000100LL);
    assert(first.intervals == 100 && first.fps() == 20 && first.longest == 50000000);
    assert(stats.percentile_ms(50) == 50 && stats.percentile_ms(95) == 50);
    assert(!stats.add(stats.last + 1024000000).intervals);
    assert(stats.percentile_ms(100) == 1024);
    auto next = stats.add(stats.last + 4000000000LL);
    assert(next.intervals == 2 && next.duration == 5024000000LL);
    assert(next.longest == 4000000000LL && stats.longest == next.longest);
    assert(stats.percentile_ms(100) == -1 && stats.bins[LatchStats::limit] == 1);
    assert(stats.percentile_ms(95) == 50);
    LatchStats fast{};
    fast.add(1);
    fast.add(250001);
    fast.add(500002);
    assert(fast.percentile_ms(50) == .25 && fast.percentile_ms(95) == .5);
}
