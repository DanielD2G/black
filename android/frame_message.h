#pragma once
#include "../native/frame_types.h"
#include <string.h>

enum { REGISTER = 1, PRESENT, CONNECTED, REGISTERED, COMPLETE,
       INPUT_REQUEST, INPUT_READY, PRESENT_POLICY, RESIZE };

typedef struct {
    uint8_t type, slot;
    int8_t previous;
    uint8_t connected;
    BlackPad pad;
} Message;

// INPUT_READY is connected if the display answers RESIZE, which drops every slot.
// INPUT_REQUEST has no buffer slot. Zero selects the original refresh policy.
static inline uint8_t black_target_fps(const char *text) {
    if (!text || !*text)
        return 0;
    unsigned value = 0;
    for (; *text; ++text) {
        if (*text < '0' || *text > '9' || value > 24)
            return 0;
        value = value * 10 + (unsigned)(*text - '0');
    }
    return value >= 24 && value <= 240 ? (uint8_t)value : 0;
}

// Preserve the v1 packet size. Only COMPLETE carries gamepad state.
static inline Message black_present_message(unsigned slot, uint32_t sync_interval, uint32_t flags) {
    Message msg = {};
    msg.type = PRESENT_POLICY;
    msg.slot = (uint8_t)slot;
    msg.previous = -1;
    msg.connected = (uint8_t)sync_interval;
    memcpy(&msg.pad, &flags, sizeof(flags));
    return msg;
}

static inline uint32_t black_present_flags(const Message *msg) {
    uint32_t flags;
    memcpy(&flags, &msg->pad, sizeof(flags));
    return flags;
}
