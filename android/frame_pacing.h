#pragma once
#include <stdint.h>

// AHardwareBuffer goes directly to SurfaceControl, without a Vulkan WSI swapchain.
// Express DXGI's queueing policy with transaction timing and layer back pressure.
enum class PresentMode { Mailbox, Immediate, Relaxed, Fifo };

struct DisplayTiming {
    int64_t vsync, period;
    float requested;
};

struct FramePacing {
    int64_t target, period;
    PresentMode mode;
    float requested;
    bool configured;

    static PresentMode policy(unsigned interval, uint32_t flags) {
        constexpr uint32_t allowTearing = 0x200;
        if (!interval)
            return flags & allowTearing ? PresentMode::Immediate : PresentMode::Mailbox;
        return interval == 1 ? PresentMode::Relaxed : PresentMode::Fifo;
    }

    int64_t schedule(unsigned interval, DisplayTiming display, int64_t now, unsigned preferred = 0) {
        const int64_t step = display.period;
        if (mode == PresentMode::Immediate || step <= 0 || display.vsync <= 0 || display.vsync > now ||
            now - display.vsync > 8 * step) {
            target = 0;
            return 0;
        }
        int64_t next = display.vsync + ((now - display.vsync) / step + 1) * step;
        // Keep fractional cadence when Android grants a different refresh
        // (e.g. 120 frames across 165 refreshes). Never round a frame period
        // up to a whole number of refreshes, or accumulate missed deadlines.
        if (preferred && interval <= 1) {
            int64_t duration = (INT64_C(1000000000) + preferred / 2) / preferred;
            if (duration < step)
                duration = step;
            if (period != step || !target)
                target = next;
            else if (target + duration <= now) {
                target = now;
                return 0;
            } else
                target += duration;
            period = step;
            return target;
        }
        if (mode == PresentMode::Mailbox) {
            target = 0;
            return next; // Supersede earlier pending buffers at the same vsync.
        }
        // Missed a deadline: present at the next opportunity, without accumulating debt.
        bool late = period == step && target && target + step * interval < next;
        if (period != step || !target || late)
            target = next;
        else
            target += step * interval;
        period = step;
        return late && mode == PresentMode::Relaxed ? 0 : target;
    }
};
