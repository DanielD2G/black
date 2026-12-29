#version 450
#extension GL_EXT_samplerless_texture_functions : require
// Joins the samples of each pixel as Direct3D 12 asks. A target with another
// numeric type or with depth is another build of this file.
#if defined(UINT)
#define SOURCE utexture2DMS
#define TEXEL uvec4
#elif defined(SINT)
#define SOURCE itexture2DMS
#define TEXEL ivec4
#else
#define SOURCE texture2DMS
#define TEXEL vec4
#endif
layout(constant_id = 0) const int samples = 4;
layout(constant_id = 1) const int mode = 3;
// The view that a program names may differ from the one that the image allows.
layout(constant_id = 2) const bool decode = false;
layout(constant_id = 3) const bool encode = false;
layout(set = 0, binding = 0) uniform SOURCE image;
layout(push_constant) uniform Move {
    ivec2 move;
};
#ifndef DEPTH
layout(location = 0) out TEXEL result;
#endif

TEXEL texel(int i) {
    TEXEL c = texelFetch(image, ivec2(gl_FragCoord.xy) + move, i);
#if !defined(UINT) && !defined(SINT)
    if (decode)
        c.rgb = mix(pow((c.rgb + 0.055) / 1.055, vec3(2.4)), c.rgb / 12.92, lessThanEqual(c.rgb, vec3(0.04045)));
#endif
    return c;
}

void main() {
    TEXEL v = texel(0);
    for (int i = 1; i < samples; ++i) {
        TEXEL next = texel(i);
        v = mode == 1 ? min(v, next) : mode == 2 ? max(v, next) : v + next;
    }
    if (mode == 3)
        v /= TEXEL(samples);
#if !defined(UINT) && !defined(SINT)
    if (encode)
        v.rgb = mix(1.055 * pow(v.rgb, vec3(1.0 / 2.4)) - 0.055, v.rgb * 12.92, lessThanEqual(v.rgb, vec3(0.0031308)));
#endif
#ifdef DEPTH
    gl_FragDepth = v.r;
#else
    result = v;
#endif
}
