#pragma once
enum { WIDTH = 3040, HEIGHT = 1904, COLS = 40, ROWS = 25, DRAWS = COLS * ROWS, VERTS = 4 * 6 };
typedef struct { float x, y, z, w, u, v; } Vertex;
static Vertex poses[2][DRAWS][VERTS];
// Precompute two animation poses so timed frames include the upload but no game simulation.
static void prepare(void) {
    static const UINT corners[][2] = {{0,0}, {1,0}, {1,1}, {1,1}, {0,1}, {0,0}};
    for (UINT p = 0; p < 2; ++p) {
        for (UINT i = 0; i < DRAWS; ++i) {
            for (UINT j = 0; j < VERTS; ++j) {
                UINT u = corners[j % 6][0], v = corners[j % 6][1];
                UINT x = (i % COLS) * 76 + (j / 6 % 2) * 38 + p * 2 + u * 36;
                UINT y = (i / COLS) * 76 + (j / 12) * 38 + 3 + v * 36;
                poses[p][i][j] = (Vertex){x * (2.f / WIDTH) - 1, 1 - y * (2.f / HEIGHT), 0, 1, u, v};
            }
        }
    }
}

enum { TEXTURES = 64 };

static inline UINT sprite_texel(UINT texture, UINT x, UINT y) {
    // 2/3 alpha and multiples of three give exact UNORM results over black.
    return 0xaa000000u | (3 * (texture + 1)) | (x * 0xff00u) | (y * 0xff0000u);
}
