#pragma once
#include "../native/frame_types.h"
#include <string.h>

enum { REGISTER = 1, PRESENT, CONNECTED, REGISTERED, COMPLETE,
       INPUT_REQUEST, INPUT_READY, PRESENT_POLICY, RESIZE,
       VIBRATE, NOTICE, SCALER };

// What else the display understands, in the slot of INPUT_READY. One from before them says zero.
// Window systems may allocate a new slot lazily, after the first present.
enum { TAKES_VIBRATE = 1, TAKES_NOTICE = 2, TAKES_SCALER = 4, TAKES_LATE_REGISTER = 8 };
// Whoever builds the display with these sources can offer to replace the upscaler of a game.
#define BLACK_SCALER 1

typedef struct {
    uint8_t type, slot;
    int8_t previous;
    uint8_t connected;
    BlackPad pad;
} Message;

// INPUT_READY is connected if the display answers RESIZE, which drops every slot.
// VIBRATE carries both motors in the triggers of the pad. NOTICE carries a pipe with UTF-16 text.
// SCALER tells which upscaler a game uses, see black_scaler_message. None of them has an answer.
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

static inline uint8_t black_motor_level(uint32_t speed) {
    return (uint8_t)(speed ? speed >> 8 ? speed >> 8 : 1 : 0);
}

static inline Message black_motor_message(uint32_t low, uint32_t high) {
    Message msg = {};
    msg.type = VIBRATE;
    msg.pad.lt = black_motor_level(low);
    msg.pad.rt = black_motor_level(high);
    return msg;
}

// `library` is 1 for XeSS and 2 for FSR. `state` is 0 while it does its work, 1 when GSR 2 replaces
// it, 2 if it cannot because the game gives no depth and 3 for anything else that it cannot take.
static inline Message black_scaler_message(uint32_t library, uint32_t state, const uint32_t *render,
                                           const uint32_t *size) {
    Message msg = {};
    msg.type = SCALER;
    msg.slot = (uint8_t)library;
    msg.connected = (uint8_t)state;
    const uint16_t sizes[] = {(uint16_t)render[0], (uint16_t)render[1], (uint16_t)size[0], (uint16_t)size[1]};
    memcpy(&msg.pad, sizes, sizeof(sizes));
    return msg;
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
