#pragma once
// Games go on drawing what has faded away: the opacity of the draw is a
// constant that has reached zero. Blending it gives back what was there, but the
// GPU still shades and blends every pixel, sometimes several times the whole
// screen. Such a draw is left out. BLACK_FADED11=0 keeps it.
//
// dxbc/faded.rs says which constants leave a component of the color at zero, and
// the blending says which components have to be. The image is the same bit for
// bit when, for each target that the draw can write:
//   - It takes all that was there, or all but the opacity of the draw.
//   - What it adds is a product with something that is zero.
//   - It holds fractions, so that a color is a number between zero and one by
//     the time it is blended, whatever the shader did.
// And the draw writes no depth, no stencil and no memory.
//
// Without the draw there is no pass either, and a pass gives an image its first
// contents and takes the one of the window back from the display. An image that
// still needs one gets the draw.
enum { FADED_ALWAYS11 = UINT32_MAX };

// Which components of an output a constant leaves at zero, as in dxbc/faded.rs.
typedef struct {
    uint32_t output, components, binding, word;
} FadedBy11;

typedef struct FadedProgram11 {
    uint32_t count;
    FadedBy11 by[];
} FadedProgram11;

typedef struct Faded11 {
    uint32_t outputs, count;
    uint8_t needs[MAX_COLORS11], always[MAX_COLORS11];
    struct { uint8_t slot, output, components; uint16_t word; } at[];
} Faded11;

int black_gpu_faded11(Gpu *g, uint32_t program, const FadedBy11 *by, uint32_t count) {
    static int off = -1;
    if (off < 0) {
        const char *flag = getenv("BLACK_FADED11");
        off = flag && !strcmp(flag, "0");
    }
    Program11 *p = g->draw ? program11(g->draw, program) : NULL;
    if (off || !p || p->faded || !count)
        return VK_SUCCESS;
    p->faded = malloc(sizeof(*p->faded) + count * sizeof(*by));
    if (!p->faded)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    p->faded->count = count;
    memcpy(p->faded->by, by, count * sizeof(*by));
    return VK_SUCCESS;
}

static int fraction11(VkFormat format) {
    switch (format) {
    case VK_FORMAT_R8_UNORM: case VK_FORMAT_R8G8_UNORM:
    case VK_FORMAT_R8G8B8A8_UNORM: case VK_FORMAT_R8G8B8A8_SRGB:
    case VK_FORMAT_B8G8R8A8_UNORM: case VK_FORMAT_B8G8R8A8_SRGB:
    case VK_FORMAT_R16_UNORM: case VK_FORMAT_R16G16_UNORM: case VK_FORMAT_R16G16B16A16_UNORM:
    case VK_FORMAT_A2B10G10R10_UNORM_PACK32: case VK_FORMAT_R5G6B5_UNORM_PACK16:
    case VK_FORMAT_A1R5G5B5_UNORM_PACK16: case VK_FORMAT_A4R4G4B4_UNORM_PACK16:
        return 1;
    default:
        return 0;
    }
}

// What must be zero for this blending to leave the target alone, or -1.
static int needs11(const uint32_t *b, VkFormat format) {
    enum { ZERO = 1, ONE, SRC_COLOR, INV_SRC_COLOR, SRC_ALPHA, INV_SRC_ALPHA, SRC_ALPHA_SAT = 11, ADD = 1, REVERSE = 3 };
    const uint32_t color = b[7] & 7;
    int needs = 0;
    if (!b[7])
        return 0;
    if (!b[0] || !fraction11(format))
        return -1;
    if (color) {
        if ((b[3] != ADD && b[3] != REVERSE) || b[1] > SRC_ALPHA_SAT)
            return -1;
        if (b[1] == SRC_ALPHA || b[1] == SRC_ALPHA_SAT)
            needs |= 8;
        else if (b[1] != ZERO)
            needs |= color;
        if (b[2] == INV_SRC_ALPHA)
            needs |= 8;
        else if (b[2] == INV_SRC_COLOR)
            needs |= color;
        else if (b[2] != ONE)
            return -1;
    }
    if (b[7] & 8) {
        if ((b[6] != ADD && b[6] != REVERSE) || b[4] > SRC_ALPHA_SAT || (b[5] != ONE && b[5] != INV_SRC_ALPHA))
            return -1;
        if (b[4] != ZERO || b[5] == INV_SRC_ALPHA)
            needs |= 8;
    }
    return needs;
}

// Null when a draw with this pipeline always leaves something.
static Faded11 *place_faded11(Gpu *g, const Variant *v) {
    const Program11 *p = program11(g->draw, v->program);
    const DescriptorLayout *l = v->descriptors;
    if (!p || !p->faded || !l || !v->outputs11 || depth_uses11(v) & DEPTH_WRITES11)
        return NULL;
    Faded11 *out = calloc(1, sizeof(*out) + p->faded->count * sizeof(*out->at));
    if (!out)
        return NULL;
    out->outputs = v->outputs11;
    uint8_t reached[MAX_COLORS11] = {0};
    for (uint32_t i = 0; i < p->faded->count; ++i) {
        const FadedBy11 *by = &p->faded->by[i];
        if (by->output >= out->outputs)
            continue;
        if (by->binding == FADED_ALWAYS11) {
            out->always[by->output] |= by->components;
            reached[by->output] |= by->components;
            continue;
        }
        uint32_t at = 0;
        while (at < l->slots && l->bindings[at].binding != by->binding)
            ++at;
        if (at == l->slots || l->bindings[at].descriptorType != VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER_DYNAMIC ||
            by->word > UINT16_MAX)
            continue;
        out->at[out->count].slot = (uint8_t)at;
        out->at[out->count].output = (uint8_t)by->output;
        out->at[out->count].components = (uint8_t)by->components;
        out->at[out->count++].word = (uint16_t)by->word;
        reached[by->output] |= by->components;
    }
    int whole = 1;
    for (uint32_t i = 0; i < out->outputs; ++i) {
        const VkFormat format = g->colors11.count ? g->colors11.formats[i] : draw_format(g);
        const int needs = format == VK_FORMAT_UNDEFINED ? 0 : needs11(i ? v->more_blends11[i - 1] : v->blend, format);
        whole &= needs >= 0 && !(needs & ~reached[i]);
        out->needs[i] = (uint8_t)needs;
    }
    if (whole)
        return out;
    free(out);
    return NULL;
}

static int faded11(const Gpu *g) {
    const struct Material *m = g->material;
    const Variant *v = g->draw ? g->draw->active : NULL;
    if (!v || !v->faded11 || !m || !m->bound || m->active != v->descriptors)
        return 0;
    const Faded11 *f = v->faded11;
    uint8_t zero[MAX_COLORS11];
    memcpy(zero, f->always, sizeof(zero));
    for (uint32_t i = 0; i < f->count; ++i) {
        const Resource *r = &m->objects[m->bound->ids[f->at[i].slot]];
        if (r->shadowed && !(constant11(r, f->at[i].word) << 1))
            zero[f->at[i].output] |= f->at[i].components;
    }
    for (uint32_t i = 0; i < f->outputs; ++i)
        if (f->needs[i] & ~zero[i])
            return 0;
    return 1;
}

static int settled11(Gpu *g) {
    const Resource *objects = g->material->objects;
    Resource *depth = depth_resource11(g, g->depth_id11);
    if (g->rendering)
        return 1;
    if (depth && depth->depth_layout == VK_IMAGE_LAYOUT_UNDEFINED && !late_depth11(g, depth, g->depth_face11))
        return 0;
    if (g->target_id11 == UINT32_MAX)
        return g->current->layout != VK_IMAGE_LAYOUT_UNDEFINED && g->current->layout != VK_IMAGE_LAYOUT_GENERAL;
    for (uint32_t i = 0; i < g->colors11.count; ++i)
        if (g->colors11.formats[i] && !(objects[g->colors11.ids[i]].initialized & (1u << g->colors11.mips[i])))
            return 0;
    return objects[g->target_id11].initialized & (1u << g->target_mip11);
}
