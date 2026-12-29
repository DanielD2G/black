#pragma once

#include "dxil_converter.hpp"

namespace {
using namespace dxil_spv;

// Vulkan leaves a signed remainder undefined where an operand is negative, and
// the Adreno gives another one with 16 bits. Its divisions are right, so the
// remainder is what the quotient leaves.
void divide_remainders(Vector<uint32_t> &words) {
    size_t found = 0;
    for (size_t i = 5; i < words.size(); i += words[i] >> 16)
        found += (words[i] & 0xffff) == spv::OpSRem;
    if (!found) return;
    Vector<uint32_t> out(words.begin(), words.begin() + 5);
    out.reserve(words.size() + 10 * found);
    auto add = [&](spv::Op op, uint32_t type, uint32_t id, uint32_t a, uint32_t b) {
        for (uint32_t word : {5u << 16 | uint32_t(op), type, id, a, b}) out.push_back(word);
        return id;
    };
    for (size_t i = 5; i < words.size(); i += words[i] >> 16) {
        const auto *w = words.data() + i;
        if ((*w & 0xffff) != spv::OpSRem) {
            out.insert(out.end(), w, w + (*w >> 16));
            continue;
        }
        const uint32_t quotient = add(spv::OpSDiv, w[1], out[3]++, w[3], w[4]);
        const uint32_t whole = add(spv::OpIMul, w[1], out[3]++, quotient, w[4]);
        add(spv::OpISub, w[1], w[2], w[3], whole);
    }
    words = std::move(out);
}
}
