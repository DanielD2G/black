#version 450
// Adapted from the first pass of Snapdragon Game Super Resolution 2, two-pass fragment variant.
//
// Copyright (c) 2024, Qualcomm Innovation Center, Inc. All rights reserved.
// SPDX-License-Identifier: BSD-3-Clause
// The conditions are in native/gsr2_license.txt.
//
// Changed here: the inputs come from another upscaler, so either depth direction, vectors of
// either resolution, parts of an image and a mask are read. The vector is the one of the nearest
// texel around, as XeSS and FSR take it.
layout(constant_id = 0) const bool INVERTED = false;
layout(constant_id = 1) const bool MASKED = false;

layout(set = 0, binding = 0) uniform highp sampler2D depth_image;
layout(set = 0, binding = 1) uniform highp sampler2D motion_image;
layout(set = 0, binding = 2) uniform mediump sampler2D mask_image;
layout(push_constant) uniform Constants {
    vec2 render;
    vec2 motion_scale; // From what the image has to how far it came in clip space.
    vec2 motion_ratio; // Texels of the vectors for each one of the depth.
    ivec2 depth_base;
    ivec2 motion_base;
    ivec2 mask_base;
    float fov;
    float mask_limit;
};
layout(location = 0) out highp vec4 result;

vec4 near(vec2 corner) {
    vec2 at = clamp(corner, vec2(1.0), max(render - 1.0, vec2(1.0))) + vec2(depth_base);
    vec4 d = textureGather(depth_image, at / vec2(textureSize(depth_image, 0)), 0);
    return INVERTED ? d : 1.0 - d;
}

float largest(vec4 v) { return max(max(v.x, v.y), max(v.z, v.w)); }

void consider(inout vec3 best, float value, vec2 offset) {
    if (value > best.x)
        best = vec3(value, offset);
}

void main() {
    ivec2 pixel = ivec2(gl_FragCoord.xy);
    vec2 corner = vec2(pixel);
    // Each has the texels (0,1) (1,1) (1,0) (0,0) of its square, y down.
    vec4 tl = near(corner);
    vec4 tr = near(corner + vec2(2.0, 0.0));
    vec4 bl = near(corner + vec2(0.0, 2.0));
    vec4 br = near(corner + vec2(2.0));

    float middle = max(max(tl.y, tr.x), max(bl.z, br.w));
    float clip_factor = 0.0;
    if (middle > 1.0e-05) {
        float separation = 1.37e-05 * fov * length(render) * middle;
        vec4 around = vec4(largest(tl), largest(tr), largest(bl), largest(br));
        vec4 same = clamp(separation / (abs(middle - around) + 1.19e-07), 0.0, 1.0);
        clip_factor = clamp(1.0 - dot(same, vec4(0.25)), 0.0, 1.0);
    }

    vec3 best = vec3(tl.y, 0.0, 0.0);
    consider(best, tl.x, vec2(-1.0, 0.0));
    consider(best, tl.z, vec2(0.0, -1.0));
    consider(best, tl.w, vec2(-1.0, -1.0));
    consider(best, tr.x, vec2(1.0, 0.0));
    consider(best, tr.w, vec2(1.0, -1.0));
    consider(best, bl.w, vec2(-1.0, 1.0));
    consider(best, bl.z, vec2(0.0, 1.0));
    consider(best, br.w, vec2(1.0, 1.0));
    vec2 nearest = clamp(corner + best.yz, vec2(0.0), render - 1.0) + 0.5;
    vec2 motion = texelFetch(motion_image, motion_base + ivec2(nearest * motion_ratio), 0).xy;

    float mask = MASKED ? clamp(texelFetch(mask_image, mask_base + pixel, 0).x, 0.0, mask_limit) : 0.0;
    result = vec4(motion * motion_scale, clip_factor, mask);
}
