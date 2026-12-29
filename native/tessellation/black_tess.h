#ifndef BLACK_TESS_H
#define BLACK_TESS_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

enum black_tess_stage {
    BLACK_DXIL_PIXEL = 0,
    BLACK_DXIL_VERTEX = 1,
    BLACK_DXIL_GEOMETRY = 2,
    BLACK_TESS_HULL = 3,
    BLACK_TESS_DOMAIN = 4,
    BLACK_DXIL_COMPUTE = 5
};

enum black_tess_status {
    BLACK_TESS_OK = 0,
    BLACK_TESS_ARGUMENT = -1,
    BLACK_TESS_CONTAINER = -2,
    BLACK_TESS_STAGE = -3,
    BLACK_TESS_RESOURCE = -4,
    BLACK_TESS_UNSUPPORTED = -5,
    BLACK_TESS_CONVERSION = -6,
    BLACK_TESS_MEMORY = -7
};

enum black_dxil_kind {
    BLACK_DXIL_SRV = 0,
    BLACK_DXIL_UAV = 1,
    BLACK_DXIL_CBV = 2,
    BLACK_DXIL_SAMPLER = 3,
    BLACK_DXIL_COUNTER = 4
};

struct black_dxil_binding {
    uint32_t stage, kind, space, reg, binding;
    uint32_t count;      /* UINT32_MAX for unbounded arrays */
    uint32_t heap;       /* direct SM 6.6 heap indexing */
    uint32_t descriptor; /* VkDescriptorType */
    uint32_t stride;     /* structured SRV/UAV element bytes, 0 for raw or direct heap; declared bytes of a CBV */
};

struct black_dxil_shader {
    uint32_t *words;
    size_t word_count;
    struct black_dxil_binding *bindings;
    size_t binding_count;
    uint32_t uav_components; /* common RWTexture2D store width, 0 if unknown or mixed */
};

/* Trusted DXC containers, DXIL stage numbers, entry point "main", set 0.
   Both arrays belong to the output and are released by black_dxil_free. */
int black_dxil_compile(const void *dxbc, size_t bytes, uint32_t stage,
                       struct black_dxil_shader *out);
/* Requires shaderStorageImageReadWithoutFormat or format specialization before use. */
int black_dxil_compile_typed_uav(const void *dxbc, size_t bytes, uint32_t stage,
                                 struct black_dxil_shader *out);
/* The device bounds each buffer descriptor exactly (robustBufferAccess2), so later
   compilations omit the guards. Set it before the first compilation. */
enum black_dxil_bounds {
    BLACK_DXIL_BOUNDED = 1,          /* storage buffers */
    BLACK_DXIL_BOUNDED_CONSTANTS = 2 /* constant buffers, if the descriptor ends with the declared bytes */
};
void black_dxil_bounded(int bounded);
// The device multiplies and adds four packed bytes in one instruction.
void black_dxil_dots(int packed);
/* What shaders with 16-bit numbers of their own ask from the device. Zero, the default,
   is nothing, for a device that does not run them. Set it before the first compilation. */
enum black_dxil_half_controls {
    BLACK_DXIL_HALF = 1,      /* infinities, NaN and signed zeros */
    BLACK_DXIL_HALF_MODES = 2 /* denormals and rounding to even, where the device has modes for them */
};
void black_dxil_half(int controls);
/* Nonzero, the default, guards groupshared arrays without a branch where it can. */
void black_dxil_straight(int straight);
/* Nonzero, the default, limits the index of a structured buffer and not each offset. */
void black_dxil_minimum(int minimum);
void black_dxil_free(struct black_dxil_shader *out);

/* Trusted DXC DXBC containers only. Lengths are in bytes. On success use
   pName = "main" and release *words with black_tess_free after module creation. */
int black_tess_compile(const void *dxbc, size_t bytes, uint32_t stage,
                       uint32_t **words, size_t *spirv_bytes);
void black_tess_free(uint32_t *words);

#ifdef __cplusplus
}
#endif
#endif
