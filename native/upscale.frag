#version 450
layout(binding = 0) uniform sampler2D source;
layout(push_constant) uniform Filter {
    vec2 origin;
    vec2 scale;
    float sharpness;
#ifdef FUSED
    uint width;
    uint height;
#endif
};
#ifndef FUSED
layout(location = 0) out vec4 color;
#endif

vec4 sampleAt(ivec2 p) {
    return texelFetch(source, clamp(p, ivec2(0), textureSize(source, 0) - 1), 0);
}

#if defined(EASU) || defined(FUSED)
// Each lane describes one of the four source pixels around the output center.
// A monotonic luma slope has high confidence, a local extremum has low confidence.
float edge(vec4 lo, vec4 center, vec4 hi, vec4 blend, inout float confidence) {
    vec4 span = max(abs(center - lo), abs(hi - center));
    vec4 slope = hi - lo;
    vec4 strength = min(abs(slope) / max(span, vec4(1e-6)), vec4(1.0));
    confidence += dot(blend, strength * strength);
    return dot(blend, slope);
}

float luma(vec4 c) { return dot(c.rgb, vec3(0.5, 1.0, 0.5)); }

// Lanczos2 approximation in the local edge basis. Stop after the first negative lobe.
vec4 weights(vec4 x, vec4 y, vec2 dir, vec2 axes, float lobe) {
    vec4 u = (x * dir.x + y * dir.y) * axes.x;
    vec4 v = (y * dir.x - x * dir.y) * axes.y;
    vec4 r2 = min(u * u + v * v, vec4(1.0 / lobe));
    vec4 window = 1.0 - lobe * r2;
    vec4 wave = 1.0 - 0.4 * r2;
    return window * window * (1.5625 * wave * wave - 0.5625);
}

vec4 easu(vec2 pos) {
    vec2 p = pos * scale - 0.5;
    ivec2 base = ivec2(floor(p));
    vec2 f = fract(p);
    // Cross-shaped footprint, with the middle 2x2 used for deringing.
    vec4 d = sampleAt(base),              e = sampleAt(base + ivec2(1,0));
    vec4 i = sampleAt(base + ivec2(0,1)), j = sampleAt(base + ivec2(1,1));
#ifdef FUSED
    // If the deringing bounds coincide the answer is independent of the
    // other eight taps. This also covers the clamped corners of the image.
    if (d == e && d == i && d == j)
        return d;
#endif
    vec4 a = sampleAt(base + ivec2(0,-1)), b = sampleAt(base + ivec2(1,-1));
    vec4 c = sampleAt(base + ivec2(-1,0)), g = sampleAt(base + ivec2(2,0));
    vec4 h = sampleAt(base + ivec2(-1,1)), k = sampleAt(base + ivec2(2,1));
    vec4 m = sampleAt(base + ivec2(0,2)),  n = sampleAt(base + ivec2(1,2));
    vec4 center = vec4(luma(d), luma(e), luma(i), luma(j));
    vec4 blend = vec4(1.0-f.x, f.x, 1.0-f.x, f.x) * vec4(1.0-f.y, 1.0-f.y, f.y, f.y);
    float confidence = 0.0;
    vec2 dir;
    dir.x = edge(vec4(luma(c),center.x,luma(h),center.z), center,
                 vec4(center.y,luma(g),center.w,luma(k)), blend, confidence);
    dir.y = edge(vec4(luma(a),luma(b),center.xy), center,
                 vec4(center.zw,luma(m),luma(n)), blend, confidence);
    dir = dot(dir, dir) < 1.0/32768.0 ? vec2(1,0) : normalize(dir);
    float strength = 0.25 * confidence * confidence;
    vec2 axes = mix(vec2(1), vec2(1.0 / max(abs(dir.x),abs(dir.y)), 0.5), strength);
    float lobe = mix(0.5, 0.21, strength);
    vec4 sides = vec4(-1,0,1,2) - f.x;
    vec4 top = weights(vec4(0,1,0,1) - f.x, vec4(-1,-1,2,2) - f.y, dir, axes, lobe);
    vec4 mid = weights(sides, vec4(-f.y), dir, axes, lobe);
    vec4 bot = weights(sides, vec4(1.0-f.y), dir, axes, lobe);
    vec4 sum = mat4(a,b,m,n) * top + mat4(c,d,e,g) * mid + mat4(h,i,j,k) * bot;
    return clamp(sum / dot(top + mid + bot, vec4(1)), min(min(d,e),min(i,j)), max(max(d,e),max(i,j)));
}
#endif

#if defined(RCAS) || defined(FUSED)
vec4 rcas(vec4 center, vec3 a, vec3 b, vec3 c, vec3 d) {
    vec3 lo = min(min(a,b), min(c,d)), hi = max(max(a,b), max(c,d));
    // Bound the negative ring weight by both black and white clipping limits.
    vec3 limit = min(min(lo, center.rgb) / max(4.0 * hi, vec3(1e-6)),
                     (1.0 - max(hi, center.rgb)) / max(4.0 * (1.0 - lo), vec3(1e-6)));
    float ring = sharpness * min(0.1875, min(limit.r, min(limit.g, limit.b)));
    return vec4((center.rgb - ring * (a + b + c + d)) / (1.0 - 4.0 * ring), center.a);
}
#endif

#ifdef FUSED
// A 14x14 output tile plus RCAS's one-pixel border. Quantizing in shared
// memory preserves the RGBA8 intermediate of the two-pass implementation.
layout(local_size_x = 16, local_size_y = 16) in;
layout(binding = 1, rgba8) uniform writeonly image2D outputImage;
shared uint tile[16 * 16];

void main() {
    ivec2 lid = ivec2(gl_LocalInvocationID.xy);
    ivec2 dst = ivec2(gl_WorkGroupID.xy) * 14 + lid - 1;
    ivec2 pos = dst - ivec2(origin);
    ivec2 size = ivec2(width, height);
    uint i = gl_LocalInvocationIndex;
    // All invocations, including those outside the image, reach the barrier.
    // Clamp to content so the black bars don't contaminate border pixels.
    vec2 center = vec2(clamp(pos, ivec2(0), size - 1)) + 0.5;
    tile[i] = packUnorm4x8(easu(center));
    barrier();
    if (any(equal(lid, ivec2(0))) || any(equal(lid, ivec2(15))) ||
        any(greaterThanEqual(dst, imageSize(outputImage))))
        return;
    vec4 result = vec4(0, 0, 0, 1);
    if (all(greaterThanEqual(pos, ivec2(0))) && all(lessThan(pos, size))) {
        result = rcas(unpackUnorm4x8(tile[i]),
                      unpackUnorm4x8(tile[i-16]).rgb, unpackUnorm4x8(tile[i-1]).rgb,
                      unpackUnorm4x8(tile[i+1]).rgb, unpackUnorm4x8(tile[i+16]).rgb);
    }
    imageStore(outputImage, dst, result);
}
#elif defined(EASU)
void main() {
    color = easu(gl_FragCoord.xy - origin);
}
#elif defined(RCAS)
void main() {
    ivec2 p = ivec2(gl_FragCoord.xy - origin);
    color = rcas(sampleAt(p), sampleAt(p + ivec2(0,-1)).rgb, sampleAt(p + ivec2(-1,0)).rgb,
                 sampleAt(p + ivec2(1,0)).rgb, sampleAt(p + ivec2(0,1)).rgb);
}
#else
void main() {
    color = textureLod(source, (gl_FragCoord.xy - origin) * scale, 0.0);
}
#endif
