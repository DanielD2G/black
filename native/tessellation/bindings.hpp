#pragma once

#include "black_tess.h"
#include "dxil_converter.hpp"

namespace {
using namespace dxil_spv;

// VkDescriptorType values. The compiler also builds without Vulkan headers.
enum Descriptor : uint32_t {
    Sampler = 0, SampledImage = 2, StorageImage = 3, UniformTexel = 4,
    StorageTexel = 5, UniformBuffer = 6, StorageBuffer = 7
};

class Bindings final : public ResourceRemappingInterface {
    const uint32_t stage;
    uint32_t next = 256;

    uint32_t slot(uint32_t kind, uint32_t reg, uint32_t space, bool heap, Descriptor descriptor) {
        if (heap) {
            if (kind == BLACK_DXIL_COUNTER) return 208;
            if (kind == BLACK_DXIL_UAV && descriptor == StorageBuffer) return 207;
            return 192 + descriptor;
        }
        // Preserve Black's existing register slots. Allocate overflow and other
        // spaces separately, since e.g. u8 would otherwise alias counter 0.
        static constexpr uint32_t base[] = {0, 160, 144, 128, 168};
        static constexpr uint32_t capacity[] = {128, 8, 16, 16, 8};
        return !space && reg < capacity[kind] ? base[kind] + reg : next++;
    }

    bool map(const D3DBinding &src, VulkanBinding &dst, uint32_t kind, Descriptor descriptor) {
        const bool heap = src.register_index == UINT32_MAX && src.register_space == UINT32_MAX &&
                          src.range_size == UINT32_MAX;
        const uint32_t reg = heap ? 0 : src.register_index;
        const uint32_t space = heap ? 0 : src.register_space;
        dst = {};
        dst.bindless.use_heap = heap;
        dst.root_constant_index = UINT32_MAX;
        if (descriptor == StorageBuffer)
            dst.descriptor_type = VulkanDescriptorType::SSBO;
        else if (descriptor == StorageTexel || descriptor == UniformTexel)
            dst.descriptor_type = VulkanDescriptorType::TexelBuffer;

        // The converter can query a CBV before its range is known, or request
        // a texel alias for a raw buffer. Keep one final record per register.
        for (auto &b : records) {
            if (b.kind == kind && b.space == space && b.reg == reg && b.heap == heap &&
                (!heap || b.descriptor == descriptor)) {
                dst.binding = b.binding;
                b.descriptor = descriptor;
                if (src.range_size != UINT32_MAX) b.count = src.range_size;
                return true;
            }
        }
        dst.binding = slot(kind, reg, space, heap, descriptor);
        records.push_back({stage, kind, space, reg, dst.binding, src.range_size, heap, descriptor, 0});
        return true;
    }

    bool view(const D3DBinding &src, VulkanBinding &dst, bool write) {
        const uint32_t kind = write ? BLACK_DXIL_UAV : BLACK_DXIL_SRV;
        switch (src.kind) {
        case DXIL::ResourceKind::RawBuffer:
        case DXIL::ResourceKind::StructuredBuffer:
            return map(src, dst, kind, StorageBuffer);
        case DXIL::ResourceKind::TypedBuffer:
            return map(src, dst, kind, write ? StorageTexel : UniformTexel);
        default:
            if (src.kind < DXIL::ResourceKind::Texture1D || src.kind > DXIL::ResourceKind::TextureCubeArray)
                return false;
            return map(src, dst, kind, write ? StorageImage : SampledImage);
        }
    }

    bool remap_srv(const D3DBinding &src, VulkanSRVBinding &dst) override {
        return view(src, dst.buffer_binding, false);
    }
    bool remap_uav(const D3DUAVBinding &src, VulkanUAVBinding &dst) override {
        return view(src.binding, dst.buffer_binding, true) &&
               (!src.counter || map(src.binding, dst.counter_binding, BLACK_DXIL_COUNTER, StorageBuffer));
    }
    bool remap_cbv(const D3DBinding &src, VulkanCBVBinding &dst) override {
        return map(src, dst.buffer, BLACK_DXIL_CBV, UniformBuffer);
    }
    bool remap_sampler(const D3DBinding &src, VulkanBinding &dst) override {
        return map(src, dst, BLACK_DXIL_SAMPLER, Sampler);
    }

    // Preserve DXIL signature rows and components. Black supplies root
    // descriptors and root constants through the same slots as table views.
    bool remap_vertex_input(const D3DStageIO &, VulkanStageIO &) override { return true; }
    bool remap_stage_input(const D3DStageIO &, VulkanStageIO &) override { return true; }
    bool remap_stage_output(const D3DStageIO &, VulkanStageIO &) override { return true; }
    bool remap_stream_output(const D3DStreamOutput &, VulkanStreamOutput &) override { return true; }
    bool has_nontrivial_stage_input_remapping() override { return false; }
    unsigned get_root_constant_word_count() override { return 0; }
    unsigned get_root_descriptor_count() override { return 0; }

public:
    explicit Bindings(uint32_t stage) : stage(stage) {}
    // D3DBinding::alignment is only the low bit of a structured stride.
    // Read the full byte width from each SRV/UAV's extended properties.
    void read_strides(const llvm::Module &module) {
        auto *resources = module.getNamedMetadata("dx.resources");
        if (!resources || !resources->getNumOperands()) return;
        auto *ranges = resources->getOperand(0);
        if (!ranges || ranges->getNumOperands() < 2) return;
        auto field = [](const llvm::MDNode *node, unsigned j) -> uint32_t {
            auto *v = llvm::dyn_cast<llvm::ConstantAsMetadata>(node->getOperand(j));
            return v ? v->getValue()->getUniqueInteger().getZExtValue() : UINT32_MAX;
        };
        for (unsigned kind : {BLACK_DXIL_SRV, BLACK_DXIL_UAV}) {
            auto *list = llvm::dyn_cast<llvm::MDNode>(ranges->getOperand(kind));
            if (!list) continue;
            const unsigned properties = kind == BLACK_DXIL_SRV ? 8 : 10;
            for (unsigned i = 0; i < list->getNumOperands(); ++i) {
                auto *view = llvm::dyn_cast<llvm::MDNode>(list->getOperand(i));
                if (!view || view->getNumOperands() <= properties ||
                    field(view, 6) != unsigned(DXIL::ResourceKind::StructuredBuffer)) continue;
                auto *tags = llvm::dyn_cast<llvm::MDNode>(view->getOperand(properties));
                if (!tags) continue;
                for (unsigned j = 0; j + 1 < tags->getNumOperands(); j += 2) {
                    if (field(tags, j) != 1) continue;
                    for (auto &b : records)
                        if (b.kind == kind && !b.heap && b.space == field(view, 3) && b.reg == field(view, 4))
                            b.stride = field(tags, j + 1);
                }
            }
        }
    }

    Vector<black_dxil_binding> records;
};
}
