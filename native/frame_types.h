#pragma once
#include <stdint.h>

enum { BLACK_SLOTS = 3 };

typedef struct {
    uint16_t buttons; // XInput bit layout.
    int16_t lx, ly, rx, ry;
    uint8_t lt, rt;
} BlackPad;
