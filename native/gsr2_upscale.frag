#version 450
// Adapted from the second pass of Snapdragon Game Super Resolution 2, two-pass fragment variant.
//
// Copyright (c) 2024, Qualcomm Innovation Center, Inc. All rights reserved.
// SPDX-License-Identifier: BSD-3-Clause
// The conditions are in native/gsr2_license.txt.
//
// Changed here: colors with more range than the display go through a curve while they are compared
// and blended, a mask can prefer the new image, and the result is written next to the history.
precision mediump float;
layout(constant_id = 0) const bool RANGE = true;
layout(constant_id = 1) const bool EXPOSED = false;

layout(set = 0, binding = 0) uniform mediump sampler2D history_image;
layout(set = 0, binding = 1) uniform mediump sampler2D motion_image;
layout(set = 0, binding = 2) uniform highp sampler2D color_image;
layout(set = 0, binding = 3) uniform highp sampler2D exposure_image;
layout(push_constant) uniform Constants {
    highp vec2 render;
    highp vec2 size;
    highp vec2 jitter;
    highp vec2 ratio;        // The width of the filter and that of the history's limits.
    highp vec2 motion_share; // The part of the image of the first pass that it filled.
    ivec2 color_base;
    highp float exposure;
    float kept; // How much of a history out of its limits stays where nothing moves.
    uint reset;
};
layout(location = 0) out vec4 history;
layout(location = 1) out highp vec4 result;

highp float light() {
    return EXPOSED ? exposure * texelFetch(exposure_image, ivec2(0), 0).x : exposure;
}

vec3 color(ivec2 at, highp float scale) {
    ivec2 texel = clamp(at, ivec2(0), ivec2(render) - 1) + color_base;
    highp vec3 c = max(texelFetch(color_image, texel, 0).xyz, vec3(0.0));
    if (RANGE) {
        c = min(c * scale, vec3(65000.0));
        c /= 1.0 + max(c.x, max(c.y, c.z));
    }
    return c;
}

float lanczos(float base) {
    float y = base - 1.0;
    float y2 = y * y;
    return (0.75 * y + y2) * y2;
}

void main() {
    highp float scale = RANGE ? light() : 1.0;
    if (!(scale > 0.0))
        scale = 1.0;
    highp vec2 uv = gl_FragCoord.xy / size;
    highp vec2 jittered = clamp(uv + jitter / render, 0.0, 1.0);
    ivec2 pixel = min(ivec2(jittered * render), ivec2(render) - 1);
    // Keep the filter off what lies past the part that the first pass filled.
    highp vec2 half_texel = 0.5 / vec2(textureSize(motion_image, 0));
    highp vec4 moved = textureLod(motion_image, min(jittered * motion_share, motion_share - half_texel), 0.0);
    highp vec2 motion = moved.xy;
    float disoccluded = moved.z;
    highp vec2 before = uv - 0.5 * motion;
    // Nothing is known about what was outside.
    bool outside = any(notEqual(before, clamp(before, 0.0, 1.0)));

    float wide = ratio.x;
    float narrow = max(1.0, 0.3 + 0.3 * wide);
    float bias = 0.5 * mix(wide, narrow, 0.25 * disoccluded);
    float bias2 = bias * bias;
    highp float speed = length(motion * size);
    float curve = mix(-2.0, -3.0, clamp(speed * 0.02, 0.0, 1.0));
    highp vec2 offset = vec2(pixel) + 0.5 - jitter - uv * render;

    const ivec2 places[5] = {ivec2(0, 1), ivec2(1, 0), ivec2(-1, 0), ivec2(0, 0), ivec2(0, -1)};
    vec4 sum = vec4(0.0);
    vec3 center = vec3(0.0), variance = vec3(0.0), lowest = vec3(1.0e4), highest = vec3(0.0);
    float total = 0.0;
    for (int i = 0; i < 5; ++i) {
        vec3 c = color(pixel + places[i], scale);
        vec2 d = offset + vec2(places[i]);
        float far = dot(d, d);
        float weight = lanczos(clamp(far * bias2, 0.0, 1.0));
        sum += vec4(c * weight, weight);
        float box = exp(far * curve);
        lowest = min(lowest, c);
        highest = max(highest, c);
        center += c * box;
        variance += c * c * box;
        total += box;
    }
    center /= total;
    variance = sqrt(abs(variance / total - center * center));

    vec3 fresh = clamp(sum.xyz / sum.w, lowest - 0.075, highest + 0.075);
    float weight = sum.w / 3.0;
    vec3 blended = max(fresh, vec3(0.0));
    if (reset == 0u && !outside) {
        vec3 old = textureLod(history_image, before, 0.0).xyz;
        float update = 1.0 - disoccluded;
        update = min(update, mix(update, weight * 10.0, clamp(10.0 * speed, 0.0, 1.0)));
        update = min(update, mix(update, weight, clamp(speed * 0.05, 0.0, 1.0)));

        vec3 limit = variance * mix(ratio.y, 1.0, max(disoccluded, clamp(speed * 0.05, 0.0, 1.0)));
        highest = min(highest, center + limit);
        lowest = max(lowest, center - limit);
        bool inside = all(lessThanEqual(lowest, old)) && all(lessThanEqual(old, highest));
        float trust = inside ? 1.0 : abs(motion.x) + abs(motion.y) > 0.000001 ? 0.0 : kept;
        old = mix(clamp(old, lowest, highest), old, trust);
        update = mix(min(update, 0.1), update, trust);

        float alpha = clamp(weight / max(1.192e-07, update + weight), 0.0, 1.0);
        blended = mix(old, blended, max(alpha, moved.w));
    }
    history = vec4(blended, 1.0);
    highp vec3 shown = blended;
    if (RANGE)
        shown = shown / (max(1.0 - max(shown.x, max(shown.y, shown.z)), 1.0 / 2048.0) * scale);
    result = vec4(shown, 1.0);
}
