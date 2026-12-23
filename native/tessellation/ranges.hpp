#pragma once

#include "dxil_converter.hpp"
#include <algorithm>

namespace {
using namespace dxil_spv;

// The largest value that each unsigned result of a shader can take, as far as
// one pass over its instructions can tell. An index that never leaves its
// array needs no check. Values of loops stay unknown.
class Ranges {
public:
    static constexpr uint32_t unknown = UINT32_MAX;

    uint32_t of(spv::Id id) const {
        auto it = most.find(id);
        return it == most.end() ? unknown : it->second;
    }

    void visit(const uint32_t *w) {
        using namespace spv;
        const uint32_t n = *w >> 16;
        auto wide = [](uint64_t v) { return v < unknown ? uint32_t(v) : unknown; };
        auto fill = [](uint32_t v) {
            for (uint32_t s = 1; s < 32; s *= 2) v |= v >> s;
            return v;
        };
        switch (Op(*w & 0xffff)) {
        case OpExecutionMode:
            if (n == 6 && w[2] == ExecutionModeLocalSize) std::copy(w + 3, w + 6, size);
            break;
        case OpDecorate:
            if (n == 4 && w[2] == DecorationBuiltIn) builtin[w[1]] = w[3];
            break;
        case OpTypeInt:
            if (w[2] == 32) words.insert(w[1]);
            break;
        case OpConstant:
            if (n == 4 && words.count(w[1])) set(w[2], w[3]);
            break;
        case OpAccessChain:
            // One component of an input, by a constant index.
            if (n == 5 && builtin.count(w[3]) && builtin[w[3]] == BuiltInLocalInvocationId && of(w[4]) < 3)
                input[w[2]] = size[of(w[4])];
            break;
        case OpLoad:
            if (auto it = input.find(w[3]); it != input.end() && it->second) set(w[2], it->second - 1);
            else if (auto b = builtin.find(w[3]); b != builtin.end()) {
                const uint64_t lanes = uint64_t(size[0]) * size[1] * size[2];
                if (b->second == BuiltInLocalInvocationIndex && lanes) set(w[2], wide(lanes - 1));
                if (b->second == BuiltInLocalInvocationId) vectors.insert(w[2]);
            }
            break;
        case OpCompositeExtract:
            if (n == 5 && vectors.count(w[3]) && w[4] < 3 && size[w[4]]) set(w[2], size[w[4]] - 1);
            break;
        case OpCopyObject:
        case OpBitcast:
            if (words.count(w[1])) set(w[2], of(w[3]));
            break;
        case OpBitwiseAnd:
            if (words.count(w[1])) set(w[2], std::min(of(w[3]), of(w[4])));
            break;
        case OpBitwiseOr:
        case OpBitwiseXor:
            // Neither can pass the sum, which is exact for disjoint bits.
            if (words.count(w[1]))
                set(w[2], std::min(fill(of(w[3]) | of(w[4])), wide(uint64_t(of(w[3])) + of(w[4]))));
            break;
        case OpIAdd:
            if (words.count(w[1])) set(w[2], wide(uint64_t(of(w[3])) + of(w[4])));
            break;
        case OpIMul:
            if (words.count(w[1])) set(w[2], wide(uint64_t(of(w[3])) * of(w[4])));
            break;
        case OpUMod:
            // Division by zero has no defined result.
            if (words.count(w[1]) && fixed(w[4])) set(w[2], std::min(of(w[3]), of(w[4]) - 1));
            break;
        case OpUDiv:
            if (words.count(w[1]) && fixed(w[4])) set(w[2], of(w[3]) / of(w[4]));
            break;
        case OpShiftRightLogical:
            if (words.count(w[1]) && fixed(w[4]) && of(w[4]) < 32) set(w[2], of(w[3]) >> of(w[4]));
            break;
        case OpShiftLeftLogical:
            if (words.count(w[1]) && fixed(w[4]) && of(w[4]) < 32) set(w[2], wide(uint64_t(of(w[3])) << of(w[4])));
            break;
        case OpBitFieldUExtract:
            if (words.count(w[1]) && fixed(w[5]) && of(w[5]) < 32) set(w[2], (1u << of(w[5])) - 1);
            break;
        case OpSelect:
            if (words.count(w[1])) set(w[2], std::max(of(w[4]), of(w[5])));
            break;
        default:
            break;
        }
        if ((*w & 0xffff) == OpConstant && n == 4 && words.count(w[1]) && w[3]) literals.insert(w[2]);
    }

private:
    bool fixed(spv::Id id) const { return literals.count(id); }
    void set(spv::Id id, uint32_t value) {
        if (value != unknown) most[id] = value;
    }

    uint32_t size[3] = {};
    UnorderedMap<spv::Id, uint32_t> most, builtin, input;
    UnorderedSet<spv::Id> words, vectors, literals;
};
}
