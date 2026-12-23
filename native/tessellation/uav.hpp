#pragma once

#include "cast.hpp"
#include "dxil_converter.hpp"
#include "dxil/dxil_common.hpp"

namespace {
using namespace dxil_spv;

// A texture store always carries four values, even for scalar targets.
// SM 6.6 encodes the element width in the typed resource annotation.
uint32_t image_width(const llvm::Module &module, const llvm::Value *value) {
    auto *handle = llvm::dyn_cast<llvm::CallInst>(value);
    if (!handle || handle->getNumArgOperands() < 3) return 0;
    if (value_is_dx_op_instrinsic(handle, DXIL::Op::AnnotateHandle)) {
        auto *props = llvm::dyn_cast<llvm::ConstantAggregate>(handle->getOperand(2));
        if (!props || props->getNumOperands() != 2) return 0;
        uint32_t type = props->getOperand(0)->getUniqueInteger().getZExtValue();
        uint32_t params = props->getOperand(1)->getUniqueInteger().getZExtValue();
        if ((type & 0xff) != unsigned(DXIL::ResourceKind::Texture2D) || !(type & (1u << 12))) return 0;
        return (params >> 8) & 0xff;
    }

    // Earlier models carry the element type in the dx.resources UAV table.
    uint32_t index;
    if (!value_is_dx_op_instrinsic(handle, DXIL::Op::CreateHandle) ||
        !get_constant_operand(handle, 2, &index)) return 0;
    auto *resources = module.getNamedMetadata("dx.resources");
    if (!resources || !resources->getNumOperands()) return 0;
    auto *ranges = resources->getOperand(0);
    if (!ranges || ranges->getNumOperands() < 2) return 0;
    auto *uavs = llvm::dyn_cast<llvm::MDNode>(ranges->getOperand(1));
    if (!uavs) return 0;
    for (unsigned i = 0; i < uavs->getNumOperands(); ++i) {
        auto *uav = llvm::dyn_cast<llvm::MDNode>(uavs->getOperand(i));
        if (!uav || uav->getNumOperands() < 7) return 0;
        auto *id = llvm::dyn_cast<llvm::ConstantAsMetadata>(uav->getOperand(0));
        if (!id || id->getValue()->getUniqueInteger().getZExtValue() != index) continue;
        auto *kind = llvm::dyn_cast<llvm::ConstantAsMetadata>(uav->getOperand(6));
        auto *var = llvm::dyn_cast<llvm::ConstantAsMetadata>(uav->getOperand(1));
        if (!kind || kind->getValue()->getUniqueInteger().getZExtValue() != unsigned(DXIL::ResourceKind::Texture2D) ||
            !var) return 0;
        using Type = llvm::Type::TypeID;
        auto *type = var->getValue()->getType();
        if (type->getTypeID() != Type::PointerTyID) return 0;
        type = type->getPointerElementType();
        while (type->getTypeID() == Type::ArrayTyID) type = type->getArrayElementType();
        if (type->getTypeID() != Type::StructTyID || type->getStructNumElements() != 1) return 0;
        type = type->getStructElementType(0);
        if (type->getTypeID() == Type::VectorTyID) return type->getVectorNumElements();
        return type->isIntegerTy() || type->isFloatingPointTy() ? 1 : 0;
    }
    return 0;
}

uint32_t uav_components(const llvm::Module &module) {
    uint32_t width = 0;
    for (auto *function : module) {
        for (auto &block : *function) {
            for (auto &inst : block) {
                auto *call = llvm::dyn_cast<llvm::CallInst>(&inst);
                if (!call || call->getNumArgOperands() < 2 ||
                    !value_is_dx_op_instrinsic(call, DXIL::Op::TextureStore)) continue;
                uint32_t n = image_width(module, call->getOperand(1));
                if (!n || n > 4 || (width && width != n)) return 0;
                width = n;
            }
        }
    }
    return width;
}
}
