// Included from the generated arithmetic translation unit inside dxil_spv.
// Whether this shader rounds halves to even, see control_halves.
thread_local bool rounded_halves = false;

// f32tof16 rounds toward zero all the same. Integers do that on every device.
// A driver may round PackHalf2x16 in any way, and forgets it where
// UnpackHalf2x16 follows.
static bool truncate_half(Converter::Impl &impl, const llvm::CallInst *instruction) {
    auto &builder = impl.builder();
    if (!impl.glsl_std450_ext) impl.glsl_std450_ext = builder.import("GLSL.std.450");
    const spv::Id word = builder.makeUintType(32), truth = builder.makeBoolType();
    auto number = [&](uint32_t value) { return builder.makeUintConstant(value); };
    auto add = [&](spv::Op op, spv::Id type, std::initializer_list<spv::Id> ids) {
        auto *made = impl.allocate(op, type);
        for (spv::Id id : ids) made->add_id(id);
        impl.add(made);
        return made->id;
    };
    auto least = [&](spv::Id value, uint32_t limit) {
        auto *made = impl.allocate(spv::OpExtInst, word);
        made->add_id(impl.glsl_std450_ext);
        made->add_literal(GLSLstd450UMin);
        made->add_id(value);
        made->add_id(number(limit));
        impl.add(made);
        return made->id;
    };
    const spv::Id bits = add(spv::OpBitcast, word, {impl.get_id_for_value(instruction->getOperand(1))});
    const spv::Id size = add(spv::OpBitwiseAnd, word, {bits, number(0x7fffffff)});
    // Everything finite past the largest half becomes that one.
    const spv::Id normal = add(spv::OpShiftRightLogical, word,
                               {add(spv::OpISub, word, {least(size, 0x477fe000), number(0x38000000)}), number(13)});
    // A denormal has no exponent and keeps the first bit of its mantissa.
    const spv::Id mantissa = add(spv::OpBitwiseOr, word,
                                 {add(spv::OpBitwiseAnd, word, {size, number(0x7fffff)}), number(0x800000)});
    const spv::Id exponent = add(spv::OpShiftRightLogical, word, {size, number(23)});
    const spv::Id places = least(add(spv::OpISub, word, {number(126), exponent}), 31);
    const spv::Id small = add(spv::OpShiftRightLogical, word, {mantissa, places});
    const spv::Id finite = add(spv::OpSelect, word,
                               {add(spv::OpULessThan, truth, {size, number(0x38800000)}), small, normal});
    const spv::Id other = add(spv::OpSelect, word, {add(spv::OpIEqual, truth, {size, number(0x7f800000)}),
                                                    number(0x7c00), number(0x7e00)});
    const spv::Id half = add(spv::OpSelect, word,
                             {add(spv::OpULessThan, truth, {size, number(0x7f800000)}), finite, other});
    const spv::Id sign = add(spv::OpBitwiseAnd, word,
                             {add(spv::OpShiftRightLogical, word, {bits, number(16)}), number(0x8000)});
    impl.rewrite_value(instruction, add(spv::OpBitwiseOr, word, {half, sign}));
    return true;
}
