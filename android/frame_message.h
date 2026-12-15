#pragma once
#include "../native/frame_types.h"

enum { REGISTER = 1, PRESENT, CONNECTED, REGISTERED, COMPLETE };

typedef struct {
    uint8_t type, slot;
    int8_t previous;
    uint8_t connected;
    BlackPad pad;
} Message;
