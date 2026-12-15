#include "black_tess.h"
#include "dxil_converter.hpp"
#include "cast.hpp"

#include <cstdlib>
#include <cstring>

namespace {
using namespace dxil_spv;

struct Bitcode {
    const uint8_t *data = nullptr;
    size_t bytes = 0;
};

uint32_t read32(const uint8_t *p) {
    uint32_t value;
    std::memcpy(&value, p, sizeof(value));
    return value;
}

int unpack(const uint8_t *p, size_t size, uint32_t stage, Bitcode &bc) {
    if (size < 32 || size > UINT32_MAX || std::memcmp(p, "DXBC", 4) ||
        read32(p + 20) != 1 || read32(p + 24) != size)
        return BLACK_TESS_CONTAINER;
    size_t count = read32(p + 28);
    if (count > (size - 32) / 4)
        return BLACK_TESS_CONTAINER;
    bool features = false;
    size_t end = 32 + count * 4;
    for (size_t i = 0; i < count; ++i) {
        size_t offset = read32(p + 32 + i * 4);
        if (offset < end || offset > size - 8 || offset % 4)
            return BLACK_TESS_CONTAINER;
        const uint8_t *part = p + offset;
        size_t n = read32(part + 4);
        if (n > size - offset - 8)
            return BLACK_TESS_CONTAINER;
        end = offset + 8 + n;
        const uint8_t *q = part + 8;
        if (!std::memcmp(part, "RTS0", 4) || !std::memcmp(part, "RDAT", 4) ||
            !std::memcmp(part, "RDEF", 4))
            return BLACK_TESS_RESOURCE;
        if (!std::memcmp(part, "SFI0", 4)) {
            if (n != 8)
                return BLACK_TESS_CONTAINER;
            features |= read32(q) || read32(q + 4);
        } else if (!std::memcmp(part, "PSV0", 4)) {
            if (n < 8 || read32(q) > n - 8)
                return BLACK_TESS_CONTAINER;
            if (read32(q + 4 + read32(q)))
                return BLACK_TESS_RESOURCE;
        } else if (!std::memcmp(part, "DXIL", 4)) {
            if (bc.data || n < 24 || n % 4 || read32(q + 4) != n / 4 ||
                std::memcmp(q + 8, "DXIL", 4))
                return BLACK_TESS_CONTAINER;
            uint32_t program = read32(q);
            if (program >> 16 != stage)
                return BLACK_TESS_STAGE;
            if ((program & 0xffff) < 0x60 || (program & 0xffff) > 0x68)
                return BLACK_TESS_UNSUPPORTED;
            size_t start = 8 + size_t(read32(q + 16));
            size_t length = read32(q + 20);
            if (start < 24 || start > n || start % 4 || length != n - start ||
                length < 4 || read32(q + start) != 0xdec04342u)
                return BLACK_TESS_CONTAINER;
            bc = {q + start, length};
        } else if (std::memcmp(part, "ISG1", 4) && std::memcmp(part, "OSG1", 4) &&
                   std::memcmp(part, "PSG1", 4) && std::memcmp(part, "STAT", 4) &&
                   std::memcmp(part, "HASH", 4) && std::memcmp(part, "ILDB", 4) &&
                   std::memcmp(part, "ILDN", 4) && std::memcmp(part, "PRIV", 4)) {
            return BLACK_TESS_UNSUPPORTED;
        }
    }
    if (!bc.data || end != size)
        return BLACK_TESS_CONTAINER;
    return features ? BLACK_TESS_UNSUPPORTED : BLACK_TESS_OK;
}

int check_entry(const LLVMBCParser &parser, uint32_t stage) {
    const auto &module = parser.get_module();
    if (module.getNamedMetadata("dx.resources") || module.getNamedMetadata("dx.rootSignature"))
        return BLACK_TESS_RESOURCE;
    auto *entries = module.getNamedMetadata("dx.entryPoints");
    auto *models = module.getNamedMetadata("dx.shaderModel");
    if (!entries || entries->getNumOperands() != 1 || !models || models->getNumOperands() != 1)
        return BLACK_TESS_STAGE;
    auto *entry = entries->getOperand(0);
    if (!entry || entry->getNumOperands() != 5 || !entry->getOperand(0))
        return BLACK_TESS_STAGE;
    if (entry->getOperand(3))
        return BLACK_TESS_RESOURCE;
    auto *model = models->getOperand(0);
    if (!model || model->getNumOperands() != 3)
        return BLACK_TESS_STAGE;
    const auto *name = llvm::dyn_cast<llvm::MDString>(model->getOperand(0));
    const bool hull = stage == BLACK_TESS_HULL;
    if (!name || name->getString() != (hull ? "hs" : "ds") ||
        Converter::get_shader_stage(parser) != (hull ? ShaderStage::Hull : ShaderStage::Domain))
        return BLACK_TESS_STAGE;
    if (!hull)
        return BLACK_TESS_OK;
    const auto *props = llvm::dyn_cast<llvm::MDNode>(entry->getOperand(4));
    if (!props)
        return BLACK_TESS_STAGE;
    for (unsigned i = 0; i + 1 < props->getNumOperands(); i += 2) {
        const auto *key = llvm::dyn_cast<llvm::ConstantAsMetadata>(props->getOperand(i));
        if (!key || key->getValue()->getUniqueInteger().getZExtValue() != unsigned(DXIL::ShaderPropertyTag::HSState))
            continue;
        const auto *state = llvm::dyn_cast<llvm::MDNode>(props->getOperand(i + 1));
        if (!state || state->getNumOperands() < 6)
            return BLACK_TESS_STAGE;
        const auto *spacing = llvm::dyn_cast<llvm::ConstantAsMetadata>(state->getOperand(4));
        // Upstream approximates Pow2 spacing with integer spacing.
        if (!spacing || spacing->getValue()->getUniqueInteger().getZExtValue() == unsigned(DXIL::TessellatorPartitioning::Pow2))
            return BLACK_TESS_UNSUPPORTED;
        return BLACK_TESS_OK;
    }
    return BLACK_TESS_STAGE;
}

bool local_storage(uint32_t sc) {
    return sc == spv::StorageClassInput || sc == spv::StorageClassOutput ||
           sc == spv::StorageClassPrivate || sc == spv::StorageClassFunction;
}

int profile(const Vector<uint32_t> &code, uint32_t stage) {
    if (code.size() < 5 || code[0] != spv::MagicNumber || code[1] != 0x10300)
        return BLACK_TESS_UNSUPPORTED;
    uint32_t model = stage == BLACK_TESS_HULL ? spv::ExecutionModelTessellationControl
                                              : spv::ExecutionModelTessellationEvaluation;
    bool entry = false, tess = false, memory = false;
    for (size_t i = 5; i < code.size();) {
        const uint32_t *w = code.data() + i;
        size_t n = w[0] >> 16;
        if (!n || n > code.size() - i)
            return BLACK_TESS_CONVERSION;
        switch (w[0] & 0xffff) {
        case spv::OpEntryPoint:
            if (entry || n < 5 || w[1] != model || std::memcmp(w + 3, "main", 5))
                return BLACK_TESS_STAGE;
            entry = true;
            break;
        case spv::OpCapability:
            if (n != 2 || (w[1] != spv::CapabilityTessellation && w[1] != spv::CapabilityShader))
                return BLACK_TESS_UNSUPPORTED;
            tess |= w[1] == spv::CapabilityTessellation;
            break;
        case spv::OpMemoryModel:
            if (memory || n != 3 || w[1] != spv::AddressingModelLogical || w[2] != spv::MemoryModelGLSL450)
                return BLACK_TESS_UNSUPPORTED;
            memory = true;
            break;
        case spv::OpExtInstImport:
            if (n != 6 || std::memcmp(w + 2, "GLSL.std.450", 13))
                return BLACK_TESS_UNSUPPORTED;
            break;
        case spv::OpExtension:
            return BLACK_TESS_UNSUPPORTED;
        case spv::OpDecorate:
        case spv::OpDecorateId:
            if (n < 3 || w[2] == spv::DecorationDescriptorSet || w[2] == spv::DecorationBinding)
                return BLACK_TESS_RESOURCE;
            break;
        case spv::OpVariable:
            if (n < 4 || !local_storage(w[3]))
                return BLACK_TESS_RESOURCE;
            break;
        case spv::OpTypePointer:
            if (n != 4 || !local_storage(w[2]))
                return BLACK_TESS_RESOURCE;
            break;
        case spv::OpTypeImage:
        case spv::OpTypeSampler:
        case spv::OpTypeSampledImage:
        case spv::OpTypeRuntimeArray:
            return BLACK_TESS_RESOURCE;
        }
        i += n;
    }
    return tess && entry && memory ? BLACK_TESS_OK : BLACK_TESS_CONVERSION;
}

bool emit(SPIRVModule &module, CFGNodePool &pool, const ConvertedFunction::Function &func, bool main) {
    if (!func.entry || !func.func)
        return false;
    CFGStructurizer cfg(func.entry, pool, module);
    module.set_entry_build_point(func.func);
    if (!(func.is_structured ? cfg.run_trivial() : cfg.run_legacy_structurizer()))
        return false;
    if (func.needs_stage_io_analysis)
        cfg.fixup_partial_stage_output_writes();
    if (main)
        module.emit_entry_point_function_body(cfg);
    else
        module.emit_leaf_function_body(func.func, cfg);
    return true;
}

struct Arena {
    Arena() { begin_thread_allocator_context(); }
    ~Arena() { end_thread_allocator_context(); }
};
}

extern "C" int black_tess_compile(const void *dxbc, size_t bytes, uint32_t stage,
                                  uint32_t **words, size_t *spirv_bytes) {
    if (words) *words = nullptr;
    if (spirv_bytes) *spirv_bytes = 0;
    if (!dxbc || !words || !spirv_bytes)
        return BLACK_TESS_ARGUMENT;
    if (stage != BLACK_TESS_HULL && stage != BLACK_TESS_DOMAIN)
        return BLACK_TESS_STAGE;

    Bitcode bc;
    int status = unpack(static_cast<const uint8_t *>(dxbc), bytes, stage, bc);
    if (status) return status;

    Arena scratch;
    LLVMBCParser parser;
    if (!parser.parse(bc.data, bc.bytes))
        return BLACK_TESS_CONTAINER;
    status = check_entry(parser, stage);
    if (status) return status;

    SPIRVModule module;
    Converter converter(parser, nullptr, module);
    // This upstream revision defaults to SPIR-V 1.6 and the Vulkan memory model.
    OptionLegacyStructurizer legacy;
    legacy.enabled = true;
    converter.add_option(legacy);
    auto result = converter.convert_entry_point();
    if (!result.node_pool || !emit(module, *result.node_pool, result.entry, true))
        return BLACK_TESS_CONVERSION;
    for (const auto &leaf : result.leaf_functions)
        if (!emit(module, *result.node_pool, leaf, false))
            return BLACK_TESS_CONVERSION;
    Vector<uint32_t> code;
    if (!module.finalize_spirv(code))
        return BLACK_TESS_CONVERSION;
    status = profile(code, stage);
    if (status) return status;
    size_t length = code.size() * sizeof(uint32_t);
    auto *copy = static_cast<uint32_t *>(std::malloc(length));
    if (!copy) return BLACK_TESS_MEMORY;
    std::memcpy(copy, code.data(), length);
    *words = copy;
    *spirv_bytes = length;
    return BLACK_TESS_OK;
}

extern "C" void black_tess_free(uint32_t *words) {
    std::free(words);
}
