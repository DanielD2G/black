// Included from the generated buffer translation unit inside dxil_spv.
thread_local bool structured_minimum = true;

// The largest value of an index, when its last operation shows it.
static uint32_t structured_most(const llvm::Value *index) {
    auto fixed = [](const llvm::Value *v, uint32_t &out) {
        auto *c = llvm::dyn_cast<llvm::ConstantInt>(v);
        if (c) out = uint32_t(c->getUniqueInteger().getZExtValue());
        return c != nullptr;
    };
    uint32_t value = 0;
    if (fixed(index, value)) return value;
    auto *op = llvm::dyn_cast<llvm::BinaryOperator>(index);
    if (!op || !fixed(op->getOperand(1), value)) return UINT32_MAX;
    switch (op->getOpcode()) {
    case llvm::Instruction::BinaryOps::And: return value;
    case llvm::Instruction::BinaryOps::LShr: return value < 32 ? UINT32_MAX >> value : UINT32_MAX;
    case llvm::Instruction::BinaryOps::URem: return value ? value - 1 : UINT32_MAX;
    default: return UINT32_MAX;
    }
}

// A view cannot contain a complete record beyond 4 GiB. Keep an
// overflowing index out of range even after the last component is added.
static spv::Id build_structured_index(Converter::Impl &impl, const llvm::Value *index,
                                      unsigned stride, const llvm::Value *byte_offset,
                                      unsigned shift, unsigned width) {
    auto &builder = impl.builder();
    auto *uint_type = llvm::dyn_cast<llvm::IntegerType>(index->getType());
    const unsigned unit = width << shift;
    RawBufferAccessSplit bytes = {};
    if (structured_minimum && stride % unit == 0 && uint_type && uint_type->getBitWidth() == 32 &&
        extract_raw_buffer_access_split(byte_offset, 1, shift, width, bytes)) {
        // A record that starts this far ends past any range that a device
        // binds, and leaves room for the words before an unaligned view.
        // Limiting the index and not each offset lets all the fields of a
        // record share one multiplication and differ by constants.
        const uint32_t last = (UINT32_MAX - 256 - (stride - 1)) / stride;
        if (structured_most(index) <= last)
            return unchecked_structured_index(impl, index, stride, byte_offset, shift, width);
        if (!impl.glsl_std450_ext) impl.glsl_std450_ext = builder.import("GLSL.std.450");
        const spv::Id type = builder.makeUintType(32);
        auto *record = impl.allocate(spv::OpExtInst, type);
        record->add_id(impl.glsl_std450_ext);
        record->add_literal(GLSLstd450UMin);
        record->add_id(impl.get_id_for_value(index));
        record->add_id(builder.makeUintConstant(last));
        impl.add(record);
        spv::Id parts[3] = {record->id};
        auto scaled = [&](spv::Id id, uint32_t scale) {
            if (scale == 1) return id;
            auto *product = impl.allocate(spv::OpIMul, type);
            product->add_ids({id, builder.makeUintConstant(scale)});
            impl.add(product);
            return product->id;
        };
        parts[0] = scaled(record->id, stride / unit);
        if (bytes.dynamic_index) parts[1] = scaled(impl.get_id_for_value(bytes.dynamic_index), uint32_t(bytes.scale));
        if (bytes.bias) parts[2] = builder.makeUintConstant(uint32_t(bytes.bias));
        return build_accumulate_offsets(impl, parts, 3);
    }
    auto offset = unchecked_structured_index(impl, index, stride, byte_offset, shift, width);
    auto *fits = impl.allocate(spv::OpULessThanEqual, builder.makeBoolType());
    fits->add_ids({impl.get_id_for_value(index), builder.makeUintConstant((UINT32_MAX - (stride - 1)) / stride)});
    impl.add(fits);
    auto *safe = impl.allocate(spv::OpSelect, builder.makeUintType(32));
    safe->add_ids({fits->id, offset, builder.makeUintConstant(UINT32_MAX - DXIL::MaxLongVectorComponents)});
    impl.add(safe);
    return safe->id;
}
