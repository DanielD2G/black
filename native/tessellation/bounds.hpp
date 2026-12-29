#pragma once

#include "dxil_converter.hpp"
#include "ranges.hpp"

namespace {
using namespace dxil_spv;

// DXIL can declare a shorter cbuffer than its root descriptor. Upstream
// widens dynamically indexed arrays to 64 KiB, so retain the declared extent.
// The binding says it too, for the range of the descriptor.
UnorderedMap<uint32_t, uint32_t> constant_sizes(const llvm::Module &module, Bindings &bindings) {
    UnorderedMap<uint32_t, uint32_t> sizes;
    auto *resources = module.getNamedMetadata("dx.resources");
    if (!resources || !resources->getNumOperands()) return sizes;
    auto *ranges = resources->getOperand(0);
    if (!ranges || ranges->getNumOperands() < 3) return sizes;
    auto *cbvs = llvm::dyn_cast<llvm::MDNode>(ranges->getOperand(2));
    if (!cbvs) return sizes;
    for (unsigned i = 0; i < cbvs->getNumOperands(); ++i) {
        auto *cbv = llvm::dyn_cast<llvm::MDNode>(cbvs->getOperand(i));
        if (!cbv || cbv->getNumOperands() < 7) continue;
        auto field = [cbv](unsigned j) -> uint32_t {
            auto *v = llvm::dyn_cast<llvm::ConstantAsMetadata>(cbv->getOperand(j));
            return v ? v->getValue()->getUniqueInteger().getZExtValue() : UINT32_MAX;
        };
        const auto size = field(6);
        if (!size || size > 65536) continue;
        for (auto &b : bindings.records)
            if (b.kind == BLACK_DXIL_CBV && b.count == 1 && !b.heap &&
                b.space == field(3) && b.reg == field(4))
                sizes[b.binding] = b.stride = size;
    }
    return sizes;
}

// Core robustBufferAccess may touch bytes elsewhere in the allocation.
// Guard runtime SSBO arrays against their descriptor range. Split blocks
// after structurization so the converter never has to restructure guards.
// A device that bounds each descriptor exactly needs no guard for them, nor for
// `constants`, whose descriptors end where the shader says that they do.
//
// Shaders that filter or classify a tile read groupshared arrays some hundred
// times per pixel, and a branch around each read costs more than the read.
// With `straight`, an index that stays inside gets no guard, and the rest read
// or combine element zero without effect when they are outside: the shader
// sees the same values as with the branch. Only stores still need one.
void guard_buffers(Vector<uint32_t> &words, const UnorderedMap<uint32_t, uint32_t> &sizes, bool bounded,
                   bool straight, bool constants) {
    using namespace spv;
    uint32_t next = words[3], boolean = 0, uint_type = 0;
    UnorderedSet<Id> storage, literals;
    UnorderedMap<Id, uint32_t> stride, array, structure, uniform, bytes, limit;
    UnorderedMap<uint32_t, Id> lengths;
    UnorderedMap<Id, Id> extent, shared;
    UnorderedMap<Id, const uint32_t *> arrays;
    UnorderedSet<Id> scalars;
    // Chains of groupshared arrays that can leave them, with the test of each.
    UnorderedMap<Id, Id> chains;
    UnorderedSet<Id> moved;
    Ranges ranges;
    bool scanned = false;
    size_t buffers = 0, inside = 0;
    // An operand that leaves memory as it was, for the atomics that have one.
    auto neutral = [&](const uint32_t *w, uint32_t &value) {
        switch (Op(*w & 0xffff)) {
        case OpAtomicIAdd: case OpAtomicISub: case OpAtomicOr: case OpAtomicXor: case OpAtomicUMax: value = 0; break;
        case OpAtomicAnd: case OpAtomicUMin: value = UINT32_MAX; break;
        case OpAtomicSMin: value = INT32_MAX; break;
        case OpAtomicSMax: value = uint32_t(INT32_MIN); break;
        default: return false;
        }
        return w[1] == uint_type;
    };
    UnorderedMap<Id, Id> zeros;
    UnorderedMap<Id, const uint32_t *> loops;
    Id block = 0;
    for (size_t i = 5; i < words.size(); i += words[i] >> 16) {
        auto *w = words.data() + i;
        auto op = Op(*w & 0xffff);
        if (op == OpTypeBool) boolean = w[1];
        if (op == OpTypeInt && w[2] == 32 && !w[3]) uint_type = w[1];
        if (op == OpTypePointer && w[2] == StorageClassStorageBuffer) storage.insert(w[1]);
        // Unlike descriptor ranges, Workgroup arrays have a static extent.
        // Out-of-range writes can otherwise corrupt the next shared variable.
        if (op == OpTypeArray) extent[w[1]] = w[3];
        if (op == OpTypePointer && w[2] == StorageClassWorkgroup && extent.count(w[3]))
            extent[w[1]] = extent.at(w[3]);
        if (op == OpVariable && w[3] == StorageClassWorkgroup && extent.count(w[1]))
            shared[w[2]] = extent.at(w[1]);
        if (straight) {
            if (op == OpFunction && !shared.empty() && !scanned) {
                ranges.branches(w, words.data() + words.size());
                scanned = true;
            }
            ranges.visit(w);
            if (op == OpTypeInt || op == OpTypeFloat) scalars.insert(w[1]);
            uint32_t value;
            if (op == OpLoad ? scalars.count(w[1]) != 0 : neutral(w, value))
                if (arrays.count(w[3]) && chains.count(w[3])) moved.insert(w[3]);
        }
        if (op == OpAccessChain && (*w >> 16) == 5 && shared.count(w[3])) {
            const uint32_t count = straight ? ranges.of(shared.at(w[3])) : 0;
            if (count != Ranges::unknown && ranges.of(w[4]) < count) {
                ++inside;
            } else {
                arrays.emplace(w[2], w);
                chains.emplace(w[2], 0);
            }
        }
        if (!constants && !sizes.empty()) {
            if (op == OpDecorate && w[2] == DecorationArrayStride) stride[w[1]] = w[3];
            if (op == OpDecorate && w[2] == DecorationBinding && sizes.count(w[3]))
                bytes[w[1]] = sizes.at(w[3]);
            if (op == OpTypeStruct && (*w >> 16) == 3 && stride.count(w[2]))
                structure[w[1]] = stride.at(w[2]);
            if (op == OpTypePointer && w[2] == StorageClassUniform && structure.count(w[3]))
                array[w[1]] = structure.at(w[3]);
            if (op == OpVariable && array.count(w[1]) && bytes.count(w[2])) {
                uint32_t step = array.at(w[1]);
                if (step) uniform[w[2]] = (bytes.at(w[2]) + step - 1) / step;
            }
            if (op == OpConstant) literals.insert(w[2]);
            if (op == OpAccessChain && (*w >> 16) == 6 && uniform.count(w[3]) && !literals.count(w[5])) {
                arrays.emplace(w[2], w);
                limit[w[2]] = uniform.at(w[3]);
            }
        }
        if (op == OpLabel) block = w[1];
        if (op == OpLoopMerge) loops.emplace(block, w);
        if (op == OpAccessChain && (*w >> 16) == 6 && storage.count(w[1])) {
            ++buffers;
            if (!bounded) arrays.emplace(w[2], w);
        }
    }
    static const bool report = std::getenv("BLACK_GPU_STATS") != nullptr;
    if (report)
        std::fprintf(stderr, "compat bounds12 buffers=%zu guards=%zu straight=%zu inside=%zu\n", buffers,
                     arrays.size(), moved.size(), inside);
    if (arrays.empty()) return;

    Vector<uint32_t> out(words.begin(), words.begin() + 5);
    Vector<size_t> incoming;
    UnorderedMap<Id, Id> exits;
    struct Sampled { const uint32_t *op; Id label, id; };
    UnorderedMap<Id, Sampled> sampled;
    size_t globals = 0;
    auto literal = [&](uint32_t value) {
        Id &constant = lengths[value];
        if (!constant) constant = next++;
        return constant;
    };
    bool new_bool = !boolean;
    if (new_bool) boolean = next++;
    Id exit = 0;
    for (size_t i = 5; i < words.size(); i += words[i] >> 16) {
        auto *w = words.data() + i;
        auto op = Op(*w & 0xffff);
        auto n = *w >> 16;
        if (op == OpFunction && !globals) globals = out.size();
        if (op == OpLabel) block = exit = w[1];
        // An OpSampledImage value may only be consumed in its own block.
        if (op == OpSampledImage) sampled.emplace(w[2], Sampled{w, exit, w[2]});
        if ((op >= OpImageSampleImplicitLod && op <= OpImageDrefGather) ||
            op == OpImage || op == OpImageQueryLod ||
            (op >= OpImageSparseSampleImplicitLod && op <= OpImageSparseDrefGather)) {
            if (auto it = sampled.find(w[3]); it != sampled.end()) {
                auto &image = it->second;
                if (image.label != exit) {
                    image.label = exit;
                    image.id = next++;
                    out.insert(out.end(), image.op, image.op + 5);
                    out[out.size() - 3] = image.id;
                }
                out.insert(out.end(), w, w + n);
                out[out.size() - n + 3] = image.id;
                continue;
            }
        }
        if (op == OpPhi)
            for (unsigned j = 4; j < n; j += 2) incoming.push_back(out.size() + j);
        if (op == OpLoopMerge && block != exit) continue;
        auto ptr = arrays.end();
        bool store = op == OpStore || op == OpAtomicStore;
        if (op == OpLoad || op == OpStore || (op >= OpAtomicLoad && op <= OpAtomicXor))
            ptr = arrays.find(w[store ? 1 : 3]);
        if (op == OpAccessChain && moved.count(w[2])) {
            const Id ok = chains[w[2]] = next++, index = next++;
            out.insert(out.end(), {5u << 16 | OpULessThan, boolean, ok, w[4], shared.at(w[3]),
                                   6u << 16 | OpSelect, uint_type, index, ok, w[4], literal(0),
                                   w[0], w[1], w[2], w[3], index});
            continue;
        }
        if (ptr == arrays.end()) {
            out.insert(out.end(), w, w + n);
            continue;
        }
        uint32_t idle = 0;
        if (!store && moved.count(w[3]) && (op == OpLoad ? scalars.count(w[1]) != 0 : neutral(w, idle))) {
            const Id ok = chains.at(w[3]), result = next++;
            Id operand = 0;
            if (op != OpLoad) {
                const Id same = literal(idle);
                operand = next++;
                out.insert(out.end(), {6u << 16 | OpSelect, uint_type, operand, ok, w[6], same});
            }
            out.insert(out.end(), w, w + n);
            out[out.size() - n + 2] = result;
            if (operand) out.back() = operand;
            Id &zero = zeros[w[1]];
            if (!zero) zero = next++;
            out.insert(out.end(), {6u << 16 | OpSelect, w[1], w[2], ok, result, zero});
            continue;
        }

        // OpLoopMerge stays in the original header next to a direct branch.
        if (block == exit && loops.count(block)) {
            auto *merge = loops.at(block);
            size_t pos = out.size();
            out.insert(out.end(), merge, merge + (*merge >> 16));
            exit = next++;
            // A single-block loop now has a separate continue construct.
            if (merge[2] == block) out[pos + 2] = exit;
            out.insert(out.end(), {2u << 16 | OpBranch, exit, 2u << 16 | OpLabel, exit});
        }
        auto *chain = ptr->second;
        Id length;
        if (auto it = shared.find(chain[3]); it != shared.end()) {
            length = it->second;
        } else if (auto it = limit.find(chain[2]); it != limit.end()) {
            auto &constant = lengths[it->second];
            if (!constant) constant = next++;
            length = constant;
        } else {
            length = next++;
            out.insert(out.end(), {5u << 16 | OpArrayLength, uint_type, length, chain[3], 0});
        }
        Id ok = next++, access = next++, join = next++;
        out.insert(out.end(), {
            5u << 16 | OpULessThan, boolean, ok, chain[(*chain >> 16) - 1], length,
            3u << 16 | OpSelectionMerge, join, SelectionControlMaskNone,
            4u << 16 | OpBranchConditional, ok, access, join,
            2u << 16 | OpLabel, access});
        Id value = next;
        out.insert(out.end(), w, w + n);
        if (!store) out[out.size() - n + 2] = next++;
        out.insert(out.end(), {2u << 16 | OpBranch, join, 2u << 16 | OpLabel, join});
        if (!store) {
            Id &zero = zeros[w[1]];
            if (!zero) zero = next++;
            out.insert(out.end(), {7u << 16 | OpPhi, w[1], w[2], zero, exit, value, access});
        }
        exits[block] = exit = join;
    }
    for (auto i : incoming)
        if (auto it = exits.find(out[i]); it != exits.end()) out[i] = it->second;
    Vector<uint32_t> added;
    if (new_bool) added.insert(added.end(), {2u << 16 | OpTypeBool, boolean});
    for (auto &entry : lengths)
        added.insert(added.end(), {4u << 16 | OpConstant, uint_type, entry.second, entry.first});
    for (auto &entry : zeros)
        added.insert(added.end(), {3u << 16 | OpConstantNull, entry.first, entry.second});
    out.insert(out.begin() + globals, added.begin(), added.end());
    out[3] = next;
    words.swap(out);
}
}
