#include "dxil_converter.hpp"
#include "cast.hpp"
#include "bindings.hpp"
#include "bounds.hpp"
#include <cstdio>

using namespace spv;

// Count checks added to stores in a fragment of a compute shader.
static unsigned checks(Vector<uint32_t> body) {
    Vector<uint32_t> code = {
        MagicNumber, 0x10300, 0, 100, 0,
        4u << 16 | OpTypeInt, 1, 32, 0,
        2u << 16 | OpTypeBool, 2,
        4u << 16 | OpConstant, 1, 3, 32,
        4u << 16 | OpConstant, 1, 4, 3,
        4u << 16 | OpConstant, 1, 5, 2,
        4u << 16 | OpConstant, 1, 6, 96,
        4u << 16 | OpTypeArray, 7, 1, 6,
        4u << 16 | OpTypePointer, 8, StorageClassWorkgroup, 7,
        4u << 16 | OpVariable, 8, 9, StorageClassWorkgroup,
        4u << 16 | OpTypePointer, 10, StorageClassWorkgroup, 1,
        5u << 16 | OpFunction, 11, 12, 0, 13,
        2u << 16 | OpLabel, 14,
    };
    code.insert(code.end(), body.begin(), body.end());
    guard_buffers(code, {}, true, true, true);
    unsigned extra = 0;
    for (size_t i = 5; i < code.size(); i += code[i] >> 16)
        extra += Op(code[i] & 0xffff) == OpULessThan && code[i + 2] >= 100;
    return extra;
}

// Counts the checks of a read of `rows[i]` in a constant buffer that declares 2 rows of the 4096 it could have.
static unsigned rows(bool exact) {
    Vector<uint32_t> code = {
        MagicNumber, 0x10300, 0, 100, 0,
        4u << 16 | OpDecorate, 6, DecorationArrayStride, 16,
        4u << 16 | OpDecorate, 9, DecorationBinding, 160,
        4u << 16 | OpTypeInt, 1, 32, 0,
        4u << 16 | OpConstant, 1, 3, 0,
        4u << 16 | OpConstant, 1, 4, 4096,
        4u << 16 | OpTypeVector, 5, 1, 4,
        4u << 16 | OpTypeArray, 6, 5, 4,
        3u << 16 | OpTypeStruct, 7, 6,
        4u << 16 | OpTypePointer, 8, StorageClassUniform, 7,
        4u << 16 | OpVariable, 8, 9, StorageClassUniform,
        4u << 16 | OpTypePointer, 10, StorageClassUniform, 5,
        5u << 16 | OpFunction, 11, 12, 0, 13,
        2u << 16 | OpLabel, 14,
        6u << 16 | OpAccessChain, 10, 21, 9, 3, 20,
        4u << 16 | OpLoad, 5, 22, 21,
    };
    guard_buffers(code, {{160, 32}}, true, true, exact);
    unsigned extra = 0;
    for (size_t i = 5; i < code.size(); i += code[i] >> 16)
        extra += Op(code[i] & 0xffff) == OpULessThan;
    return extra;
}

int main() {
    // if (i < 32) a[i*3+2] = 2; a[i] = 2;
    Vector<uint32_t> branch = {
        5u << 16 | OpULessThan, 2, 21, 20, 3,
        3u << 16 | OpSelectionMerge, 23, 0,
        4u << 16 | OpBranchConditional, 21, 22, 23,
        2u << 16 | OpLabel, 22,
        5u << 16 | OpIMul, 1, 24, 20, 4,
        5u << 16 | OpIAdd, 1, 25, 24, 5,
        5u << 16 | OpAccessChain, 10, 26, 9, 25,
        3u << 16 | OpStore, 26, 5,
        2u << 16 | OpBranch, 23,
        2u << 16 | OpLabel, 23,
        5u << 16 | OpAccessChain, 10, 27, 9, 20,
        3u << 16 | OpStore, 27, 5,
    };
    unsigned guarded = checks(branch);
    branch.insert(branch.end(), {2u << 16 | OpBranch, 22});
    unsigned joined = checks(branch);
    // do { a[i] = 2; i += 3; } while (i < 96);
    Vector<uint32_t> loop = {
        2u << 16 | OpBranch, 30,
        2u << 16 | OpLabel, 30,
        7u << 16 | OpPhi, 1, 31, 5, 14, 33, 30,
        5u << 16 | OpAccessChain, 10, 32, 9, 31,
        3u << 16 | OpStore, 32, 5,
        5u << 16 | OpIAdd, 1, 33, 31, 4,
        5u << 16 | OpULessThan, 2, 34, 33, 6,
        4u << 16 | OpLoopMerge, 35, 30, 0,
        4u << 16 | OpBranchConditional, 34, 30, 35,
        2u << 16 | OpLabel, 35,
    };
    unsigned bounded = checks(loop);
    loop[7] = 6; // The first iteration starts out of bounds.
    unsigned outside = checks(loop);
    std::printf("guarded=%u joined=%u bounded=%u outside=%u rows=%u,%u\n", guarded, joined, bounded, outside, rows(false),
                rows(true));
    return guarded != 1 || joined != 2 || bounded != 0 || outside != 1 || rows(false) != 1 || rows(true) != 0;
}
