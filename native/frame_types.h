#pragma once
#include <stdint.h>

// Five frames in rotation and one image that a game draws into.
enum { BLACK_FRAMES = 5, BLACK_SLOTS = BLACK_FRAMES + 1 };

typedef struct {
    uint16_t buttons; // XInput bit layout.
    int16_t lx, ly, rx, ry;
    uint8_t lt, rt;
} BlackPad;
