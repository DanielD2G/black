#ifndef BLACK_TESS_H
#define BLACK_TESS_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

enum black_tess_stage {
    BLACK_TESS_HULL = 3,
    BLACK_TESS_DOMAIN = 4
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

/* Trusted DXC DXBC containers only. Lengths are in bytes. On success use
   pName = "main" and release *words with black_tess_free after module creation. */
int black_tess_compile(const void *dxbc, size_t bytes, uint32_t stage,
                       uint32_t **words, size_t *spirv_bytes);
void black_tess_free(uint32_t *words);

#ifdef __cplusplus
}
#endif
#endif
