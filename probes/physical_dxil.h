// Offline only. Heap arrays are intermediate and require per-use specialization.
typedef struct {
    uint32_t cbvs, uavs;
    int raw, images, invalid;
} Layout;

static dxil_spv_bool reject(Layout *p) {
    p->invalid = 1;
    return DXIL_SPV_FALSE;
}

static int singleton(const dxil_spv_d3d_binding *b, unsigned space) {
    return b->stage == DXIL_SPV_STAGE_COMPUTE && b->range_size == 1 && b->register_space == space;
}

static dxil_spv_bool heap(Layout *p, const dxil_spv_d3d_binding *b, dxil_spv_vulkan_binding *dst,
                          unsigned slot, dxil_spv_resource_kind kind) {
    if (!p->images || b->stage != DXIL_SPV_STAGE_COMPUTE || b->kind != kind ||
        b->register_index != UINT32_MAX || b->register_space != UINT32_MAX ||
        b->range_size != UINT32_MAX)
        return reject(p);
    *dst = (dxil_spv_vulkan_binding){.binding = slot, .bindless.use_heap = DXIL_SPV_TRUE};
    return DXIL_SPV_TRUE;
}

static dxil_spv_bool srv(void *ctx, const dxil_spv_d3d_binding *b, dxil_spv_srv_vulkan_binding *dst) {
    Layout *p = ctx;
    *dst = (dxil_spv_srv_vulkan_binding){0};
    if (b->kind != DXIL_SPV_RESOURCE_KIND_RAW_BUFFER)
        return heap(p, b, &dst->buffer_binding, 0, DXIL_SPV_RESOURCE_KIND_TEXTURE_2D);
    if (!singleton(b, 1) || b->register_index != 1 || p->raw)
        return reject(p);
    p->raw = 1;
    dst->buffer_binding.binding = 1;
    dst->buffer_binding.descriptor_type = DXIL_SPV_VULKAN_DESCRIPTOR_TYPE_SSBO;
    return DXIL_SPV_TRUE;
}

static dxil_spv_bool sampler(void *ctx, const dxil_spv_d3d_binding *b, dxil_spv_vulkan_binding *dst) {
    return heap(ctx, b, dst, 128, DXIL_SPV_RESOURCE_KIND_SAMPLER);
}

static dxil_spv_bool cbv(void *ctx, const dxil_spv_d3d_binding *b, dxil_spv_cbv_vulkan_binding *dst) {
    Layout *p = ctx;
    unsigned reg = b->register_index;
    if (!singleton(b, 0) || b->kind != DXIL_SPV_RESOURCE_KIND_CONSTANT_BUFFER ||
        (p->raw ? reg != 14 : reg >= 14) || (p->cbvs & (1u << reg)))
        return reject(p);
    p->cbvs |= 1u << reg;
    *dst = (dxil_spv_cbv_vulkan_binding){.vulkan.uniform_binding.binding = p->raw ? 144 : 144 + reg};
    return DXIL_SPV_TRUE;
}

static dxil_spv_bool uav(void *ctx, const dxil_spv_uav_d3d_binding *src, dxil_spv_uav_vulkan_binding *dst) {
    Layout *p = ctx;
    const dxil_spv_d3d_binding *b = &src->d3d_binding;
    *dst = (dxil_spv_uav_vulkan_binding){0};
#ifdef BLACK_REFERENCE_VIEWS
    if (p->images && !src->has_counter && b->kind == DXIL_SPV_RESOURCE_KIND_TEXTURE_3D)
        return heap(p, b, &dst->buffer_binding, 160, DXIL_SPV_RESOURCE_KIND_TEXTURE_3D);
#endif
    if (p->images && !src->has_counter)
        return heap(p, b, &dst->buffer_binding, 160, DXIL_SPV_RESOURCE_KIND_TEXTURE_2D);
    unsigned reg = b->register_index;
    if (p->raw || !singleton(b, 0) || reg >= 8 || (p->uavs & (1u << reg)) ||
        (b->kind != DXIL_SPV_RESOURCE_KIND_STRUCTURED_BUFFER &&
         (b->kind != DXIL_SPV_RESOURCE_KIND_RAW_BUFFER || src->has_counter)))
        return reject(p);
    p->uavs |= 1u << reg;
    dst->buffer_binding.binding = 160 + reg;
    dst->buffer_binding.descriptor_type = DXIL_SPV_VULKAN_DESCRIPTOR_TYPE_SSBO;
    if (src->has_counter) {
        dst->counter_binding = dst->buffer_binding;
        dst->counter_binding.binding += 8;
    }
    return DXIL_SPV_TRUE;
}

static int scan(dxil_spv_parsed_blob shader, Layout *p) {
    Layout check = {0};
    // The C scan can return success even when a callback rejected a resource.
    if (dxil_spv_parsed_blob_get_shader_stage(shader) != DXIL_SPV_STAGE_COMPUTE ||
        dxil_spv_parsed_blob_scan_resources(shader, srv, sampler, cbv, uav, &check) != DXIL_SPV_SUCCESS ||
        check.invalid || !(check.raw ? check.cbvs == (1u << 14) : check.uavs != 0))
        return 0;
    // Heap callbacks precede static registers in the converter.
    p->images = check.raw;
    return 1;
}
