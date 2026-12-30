#pragma once

#ifdef VK_EXT_host_image_copy
// Query the exact sampled image usage. Vulkan guarantees optimal device
// access for supported block-compressed formats. For plain images require
// the explicit performance result, since losing native tile compression
// would penalize every subsequent draw to save one transfer.
static int host_format11(Gpu *g, const Resource *r, const VkImageCreateInfo *image) {
    uint32_t dim = sample_formats[r->key.format].block.dim;
    size_t base = (size_t)blocks(r->width, dim) * blocks(r->height, dim) * r->block_bytes;
    if (!g->host_layout11 || !g->host_copy11 || base < (1u << 20))
        return 0;
    VkFormatProperties3KHR bits = {.sType = VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_3_KHR};
    VkFormatProperties2 props = {.sType = VK_STRUCTURE_TYPE_FORMAT_PROPERTIES_2, .pNext = &bits};
    vkGetPhysicalDeviceFormatProperties2(g->physical, r->format, &props);
    if (!(bits.optimalTilingFeatures & VK_FORMAT_FEATURE_2_HOST_IMAGE_TRANSFER_BIT_EXT))
        return 0;
    VkPhysicalDeviceImageFormatInfo2 fmt = {
        .sType = VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_IMAGE_FORMAT_INFO_2,
        .type = image->imageType, .format = r->format, .tiling = image->tiling,
        .usage = image->usage | VK_IMAGE_USAGE_HOST_TRANSFER_BIT_EXT, .flags = image->flags};
    VkHostImageCopyDevicePerformanceQueryEXT perf = {
        .sType = VK_STRUCTURE_TYPE_HOST_IMAGE_COPY_DEVICE_PERFORMANCE_QUERY_EXT};
    VkImageFormatProperties2 result = {.sType = VK_STRUCTURE_TYPE_IMAGE_FORMAT_PROPERTIES_2,
                                       .pNext = dim == 1 ? &perf : NULL};
    if (vkGetPhysicalDeviceImageFormatProperties2(g->physical, &fmt, &result) != VK_SUCCESS ||
        (dim == 1 && !perf.optimalDeviceAccess))
        return 0;
    const VkImageFormatProperties *p = &result.imageFormatProperties;
    return r->width <= p->maxExtent.width && r->height <= p->maxExtent.height &&
           r->levels <= p->maxMipLevels && r->key.layers <= p->maxArrayLayers &&
           (p->sampleCounts & image->samples);
}

// During restoration each full mip starts on a packet boundary. Decode
// into bounded rows and submit the tail mips together. Advance the caller's
// cursor only on success so a failed host copy can restart from byte zero.
static int host_restore11(Gpu *g, const Resource *r, PackedRead11 *packed, const VkBufferImageCopy *copies,
                          uint32_t count, size_t bytes, VkMemoryToImageCopyEXT *regions) {
    uint32_t dim = sample_formats[r->key.format].block.dim, block = r->block_bytes;
    size_t capacity = bytes < (1u << 20) ? bytes : (1u << 20);
    uint8_t *tile = malloc(capacity);
    if (!tile)
        return VK_ERROR_OUT_OF_HOST_MEMORY;
    PackedRead11 cursor = {.src = packed->src, .length = packed->length};
    VkCopyMemoryToImageInfoEXT copy = {
        .sType = VK_STRUCTURE_TYPE_COPY_MEMORY_TO_IMAGE_INFO_EXT, .dstImage = r->image,
        .dstImageLayout = VK_IMAGE_LAYOUT_GENERAL, .pRegions = regions};
    int rc = VK_SUCCESS;
    size_t used = 0;
    for (uint32_t i = 0; i < count && !rc; ++i) {
        VkExtent3D extent = copies[i].imageExtent;
        size_t row = (size_t)blocks(extent.width, dim) * block;
        uint32_t step = (uint32_t)(capacity / row) * dim;
        for (uint32_t y = 0; y < extent.height && !rc; y += step) {
            uint32_t h = extent.height - y < step ? extent.height - y : step;
            size_t span = row * blocks(h, dim);
            if (used + span > capacity || copy.regionCount == TEXTURE_LEVELS11) {
                rc = g->host_copy11(g->device, &copy);
                if (rc)
                    break;
                used = copy.regionCount = 0;
            }
            if (!h || !unpack_blocks11(&cursor, tile + used, span, block)) {
                rc = VK_ERROR_INITIALIZATION_FAILED;
                break;
            }
            regions[copy.regionCount++] = (VkMemoryToImageCopyEXT){
                .sType = VK_STRUCTURE_TYPE_MEMORY_TO_IMAGE_COPY_EXT, .pHostPointer = tile + used,
                .imageSubresource = copies[i].imageSubresource, .imageOffset = {0, (int32_t)y, 0},
                .imageExtent = {extent.width, h, 1}};
            used += span;
        }
    }
    if (!rc)
        rc = cursor.left ? VK_ERROR_INITIALIZATION_FAILED : g->host_copy11(g->device, &copy);
    free(cursor.scratch);
    free(tile);
    if (!rc) {
        packed->src = cursor.src;
        packed->length = cursor.length;
        g->material->host_restored11 += bytes;
    }
    return rc;
}

// Only complete first writes can get here. No prior command has read,
// transitioned, or written these subresources. GENERAL is a required
// host-copy destination layout. Move to the normal shader layout on the
// same queue that will consume the image, alongside ordinary uploads.
static int host_upload11(Gpu *g, Resource *r, const Pixels *src, PackedRead11 *packed,
                         const VkBufferImageCopy *copies, uint32_t count, size_t bytes) {
    VkMemoryToImageCopyEXT regions[TEXTURE_LEVELS11];
    uint32_t dim = sample_formats[r->key.format].block.dim, block = r->block_bytes;
    if (packed && (packed->left || packed->decoded))
        return VK_NOT_READY;
    for (uint32_t i = 0; src && i < count; ++i) {
        size_t row = (size_t)src[i].pitch / block * dim;
        if (src[i].pitch % block || row > UINT32_MAX || src[i].pitch > INT32_MAX)
            return VK_NOT_READY;
        regions[i] = (VkMemoryToImageCopyEXT){
            .sType = VK_STRUCTURE_TYPE_MEMORY_TO_IMAGE_COPY_EXT, .pHostPointer = src[i].data,
            .memoryRowLength = (uint32_t)row, .imageSubresource = copies[i].imageSubresource,
            .imageExtent = copies[i].imageExtent};
    }
    VkImageSubresourceLayers first = copies[0].imageSubresource;
    VkHostImageLayoutTransitionInfoEXT transition = {
        .sType = VK_STRUCTURE_TYPE_HOST_IMAGE_LAYOUT_TRANSITION_INFO_EXT, .image = r->image,
        .oldLayout = VK_IMAGE_LAYOUT_UNDEFINED, .newLayout = VK_IMAGE_LAYOUT_GENERAL,
        .subresourceRange = {VK_IMAGE_ASPECT_COLOR_BIT, first.mipLevel, count, first.baseArrayLayer, 1}};
    VkCopyMemoryToImageInfoEXT copy = {
        .sType = VK_STRUCTURE_TYPE_COPY_MEMORY_TO_IMAGE_INFO_EXT, .dstImage = r->image,
        .dstImageLayout = transition.newLayout, .regionCount = count, .pRegions = regions};
    int rc = g->host_layout11(g->device, 1, &transition);
    if (!rc)
        rc = packed ? host_restore11(g, r, packed, copies, count, bytes, regions)
                    : g->host_copy11(g->device, &copy);
    if (rc) {
        // A complete first write may discard an unsuccessful attempt
        // from UNDEFINED. Never mask a device loss or a validation error.
        if (rc != VK_ERROR_OUT_OF_DEVICE_MEMORY && rc != VK_ERROR_OUT_OF_HOST_MEMORY)
            return rc;
        ++g->material->host_fallback11;
        return VK_NOT_READY;
    }
    VkImageMemoryBarrier ready = {.sType = VK_STRUCTURE_TYPE_IMAGE_MEMORY_BARRIER,
        .srcAccessMask = VK_ACCESS_HOST_WRITE_BIT, .dstAccessMask = VK_ACCESS_SHADER_READ_BIT,
        .oldLayout = transition.newLayout, .newLayout = VK_IMAGE_LAYOUT_SHADER_READ_ONLY_OPTIMAL,
        .srcQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED, .dstQueueFamilyIndex = VK_QUEUE_FAMILY_IGNORED,
        .image = r->image, .subresourceRange = transition.subresourceRange};
    vkCmdPipelineBarrier(g->cmd, VK_PIPELINE_STAGE_HOST_BIT, g->adapter->shader_stages,
                         0, 0, NULL, 0, NULL, 1, &ready);
    r->referenced = g->batch;
    g->stats.frame.upload_bytes += bytes;
    g->material->host_bytes11 += bytes;
    return VK_SUCCESS;
}
#endif
