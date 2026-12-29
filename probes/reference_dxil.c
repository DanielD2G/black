#include <stdio.h>
#include <stdint.h>
#include <dxil_spirv_c.h>

#ifdef BLACK_REFERENCE_COMPUTE
#ifdef BLACK_REFERENCE_FIXED
#error "Fixed bindings are only for offline validation"
#endif
#include "reference_compute.h"
#endif

#ifdef BLACK_REFERENCE_PHYSICAL
#ifndef BLACK_REFERENCE_FIXED
#error "Physical mapping requires the offline fixed binding probe"
#endif
#include "physical_dxil.h"
#else
// Probe bindings use separate sets for each descriptor class.
static dxil_spv_vulkan_binding remap(const dxil_spv_d3d_binding *src, unsigned set) {
    dxil_spv_vulkan_binding dst = {.set = set};
    if (src->register_index == UINT32_MAX && src->register_space == UINT32_MAX &&
        src->range_size == UINT32_MAX) {
        dst.bindless.use_heap = DXIL_SPV_TRUE;
        dst.binding = src->kind;
    } else {
        dst.binding = src->register_index;
        dst.set += 4 + src->register_space * 4;
    }
    if (src->kind == DXIL_SPV_RESOURCE_KIND_RAW_BUFFER ||
        src->kind == DXIL_SPV_RESOURCE_KIND_STRUCTURED_BUFFER)
        dst.descriptor_type = DXIL_SPV_VULKAN_DESCRIPTOR_TYPE_SSBO;
    return dst;
}

static dxil_spv_bool srv(void *ctx, const dxil_spv_d3d_binding *src, dxil_spv_srv_vulkan_binding *dst) {
    (void)ctx;
    *dst = (dxil_spv_srv_vulkan_binding){.buffer_binding = remap(src, 0)};
    return DXIL_SPV_TRUE;
}

static dxil_spv_bool uav(void *ctx, const dxil_spv_uav_d3d_binding *src, dxil_spv_uav_vulkan_binding *dst) {
    (void)ctx;
    *dst = (dxil_spv_uav_vulkan_binding){.buffer_binding = remap(&src->d3d_binding, 1)};
    if (src->has_counter) {
        dst->counter_binding = dst->buffer_binding;
        dst->counter_binding.set += 16;
        dst->counter_binding.descriptor_type = DXIL_SPV_VULKAN_DESCRIPTOR_TYPE_SSBO;
    }
    return DXIL_SPV_TRUE;
}

static dxil_spv_bool sampler(void *ctx, const dxil_spv_d3d_binding *src, dxil_spv_vulkan_binding *dst) {
    (void)ctx;
    *dst = remap(src, 2);
    return DXIL_SPV_TRUE;
}

static dxil_spv_bool cbv(void *ctx, const dxil_spv_d3d_binding *src, dxil_spv_cbv_vulkan_binding *dst) {
    (void)ctx;
    *dst = (dxil_spv_cbv_vulkan_binding){.vulkan.uniform_binding = remap(src, 3)};
    return DXIL_SPV_TRUE;
}

#endif

int main(void) {
#ifdef BLACK_REFERENCE_COMPUTE
    const size_t n = sizeof bytes;
#else
    static uint8_t bytes[(1 << 20) + 1];
    const size_t n = fread(bytes, 1, sizeof bytes, stdin);
    if (ferror(stdin) || n < 32 || n == sizeof bytes)
        return 2;
#endif
    dxil_spv_parsed_blob shader = NULL;
    dxil_spv_converter converter = NULL;
    dxil_spv_compiled_spirv spirv = {0};
    dxil_spv_begin_thread_allocator_context();
    int rc = 3;
#ifdef BLACK_REFERENCE_PHYSICAL
    Layout layout = {0};
    void *ctx = &layout;
#else
    void *ctx = NULL;
#endif
    if (dxil_spv_parse_dxil_blob(bytes, n, &shader) == DXIL_SPV_SUCCESS &&
#ifdef BLACK_REFERENCE_PHYSICAL
        scan(shader, &layout) &&
#endif
        dxil_spv_create_converter(shader, &converter) == DXIL_SPV_SUCCESS) {
        dxil_spv_converter_set_srv_remapper(converter, srv, ctx);
        dxil_spv_converter_set_uav_remapper(converter, uav, ctx);
        dxil_spv_converter_set_sampler_remapper(converter, sampler, ctx);
        dxil_spv_converter_set_cbv_remapper(converter, cbv, ctx);
        dxil_spv_option_ssbo_alignment alignment = {{DXIL_SPV_OPTION_SSBO_ALIGNMENT}, 4};
#ifdef BLACK_REFERENCE_FIXED
        dxil_spv_option_vulkan_memory_model model = {{DXIL_SPV_OPTION_VULKAN_MEMORY_MODEL}, DXIL_SPV_FALSE};
        dxil_spv_option_legacy_structurizer legacy = {{DXIL_SPV_OPTION_LEGACY_STRUCTURIZER}, DXIL_SPV_TRUE};
#endif
#ifdef BLACK_REFERENCE_PHYSICAL
        // Preserve 2D local sizes instead of synthesizing a linear quad dispatch.
        dxil_spv_option_compute_shader_derivatives_quad quad = {
            {DXIL_SPV_OPTION_COMPUTE_SHADER_DERIVATIVES_QUAD}, DXIL_SPV_TRUE};
        // Defer the image format choice until the DXIL and SPIR-V links agree.
        dxil_spv_option_typed_uav_read_without_format typed = {
            {DXIL_SPV_OPTION_TYPED_UAV_READ_WITHOUT_FORMAT}, DXIL_SPV_TRUE};
#endif
        if (dxil_spv_converter_add_option(converter, &alignment.base) == DXIL_SPV_SUCCESS &&
#ifdef BLACK_REFERENCE_FIXED
            dxil_spv_converter_add_option(converter, &model.base) == DXIL_SPV_SUCCESS &&
            dxil_spv_converter_add_option(converter, &legacy.base) == DXIL_SPV_SUCCESS &&
#endif
#ifdef BLACK_REFERENCE_PHYSICAL
            dxil_spv_converter_add_option(converter, &quad.base) == DXIL_SPV_SUCCESS &&
            dxil_spv_converter_add_option(converter, &typed.base) == DXIL_SPV_SUCCESS &&
#endif
            dxil_spv_converter_run(converter) == DXIL_SPV_SUCCESS &&
#ifdef BLACK_REFERENCE_PHYSICAL
            !layout.invalid &&
#endif
            dxil_spv_converter_get_compiled_spirv(converter, &spirv) == DXIL_SPV_SUCCESS &&
            spirv.size && spirv.size <= (16u << 20)) {
#ifdef BLACK_REFERENCE_COMPUTE
            rc = run_shader(&spirv);
#else
            rc = fwrite(spirv.data, 1, spirv.size, stdout) == spirv.size ? 0 : 4;
#endif
        }
    }
    if (converter)
        dxil_spv_converter_free(converter);
    if (shader)
        dxil_spv_parsed_blob_free(shader);
    dxil_spv_end_thread_allocator_context();
    return rc;
}
