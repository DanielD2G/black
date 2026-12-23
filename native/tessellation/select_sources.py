"""Select the upstream functions that Black uses in the build tree. Never edit the snapshots."""
from hashlib import sha256
from pathlib import Path
import sys

src, out = map(Path, sys.argv[1:])
out.mkdir(parents=True, exist_ok=True)
for listing, root in (("upstream.sha256", src), ("dxbc-spirv.sha256", src.with_name("dxbc-spirv"))):
    for line in Path(__file__).with_name(listing).read_text().splitlines():
        expected, name = line.split("  ", 1)
        if sha256((root / name).read_bytes()).hexdigest() != expected:
            raise SystemExit(f"Unexpected {root.name} source: {name}")


def generate(name, data):
    dest = out / name
    if not dest.is_file() or dest.read_text() != data:
        dest.write_text(data)


names = (src / "dxil_parser.cpp").read_text()
end = names.index("Vector<uint8_t> &DXILContainerParser::get_blob()")
generate("names.cpp", names[:end] + "} // namespace dxil_spv\n")

dispatch = (src / "opcodes/opcodes_dxil_builtins.cpp").read_text()
# Graphics and compute share the resource, arithmetic and wave instructions.
# Mesh, ray tracing and work graphs require separate Vulkan pipelines.
first = dispatch.index("\t\t// dxil_ray_tracing.cpp")
last = dispatch.index("\n\t}\n\n#undef OP", first)
dispatch = dispatch[:first].rstrip() + dispatch[last:]
guard = dispatch.index("\tif (impl.options.descriptor_qa_enabled", dispatch.index("bool analyze_dxil_instruction_primary_pass("))
dispatch = dispatch[:guard] + (
    "\tif (opcode >= unsigned(DXIL::Op::Count) || !global_dispatcher.builder_lut[opcode])\n"
    "\t\treturn false;\n\n"
) + dispatch[guard:]
generate("dispatch.cpp", dispatch)

cfg = (src / "cfg_structurizer_new.cpp").read_text()
first = cfg.index("void CFGStructurizer::run_common_preamble()")
last = cfg.index("\n}", first) + 2
generate("preamble.cpp", cfg[:cfg.index("namespace dxil_spv")] + "namespace dxil_spv {\n" + cfg[first:last] + "\n}\n")

# D3D excludes the base vertex from SV_VertexID, so the shader subtracts it.
# bind_geometry applies StartInstanceLocation to the input buffers, and the
# instance index already has D3D semantics. Subtracting its base again would
# reset SV_InstanceID at each emulated instance divisor boundary.
resources = (src / "opcodes/dxil/dxil_resources.cpp").read_text()
both = "if (builtin == spv::BuiltInInstanceIndex || builtin == spv::BuiltInVertexIndex)"
if resources.count(both, 0, resources.index("static spv::Id get_builtin_load_type(")) != 1:
    raise SystemExit("Unexpected dxil-spirv builtin loads")
generate("resources.cpp", resources.replace(both, "if (builtin == spv::BuiltInVertexIndex)", 1))

# Raw vectors can straddle the end of a byte-address view. Split them before
# descriptor type analysis so each component has its own bounds check.
buffer = (src / "opcodes/dxil/dxil_buffer.cpp").read_text()
first = buffer.index("\n{", buffer.index("unsigned raw_access_byte_address_vectorize("))
last = buffer.index("\n}", first)
buffer = buffer[:first] + "\n{\n\treturn 1;" + buffer[last:]
# Preserve the original structured index before upstream folds offsets and
# stride into 32-bit arithmetic. Leave the verified upstream snapshot intact.
buffer = buffer.replace("static spv::Id build_structured_index(", "static spv::Id unchecked_structured_index(")
start = buffer.index("unsigned raw_buffer_data_type_to_addr_shift_log2(")
generate("buffer.cpp", buffer[:start] + '#include "structured.hpp"\n\n' + buffer[start:])

# The device enables neither the Vulkan memory model nor SPIR-V 1.6, and the
# passes that link the stages read SPIR-V 1.3.
converter = (src / "dxil_converter.cpp").read_text()
model = """		// This is new code, might as well exercise it.
		execution_mode_meta.memory_model = spv::MemoryModelVulkan;
"""
if converter.count(model) != 1:
    raise SystemExit("Unexpected dxil-spirv memory model")
generate("converter.cpp", converter.replace(model, ""))

tokens = (src / "bc/module_dxbc_ir.cpp").read_text()
for option in ("Float16", "Int16"):
    # Minimum precision is a hint. The device leaves 16-bit arithmetic off.
    wide = f"options.min16Options.enable{option} = true;"
    if tokens.count(wide) != 1:
        raise SystemExit("Unexpected dxbc-spirv precision options")
    tokens = tokens.replace(wide, wide.replace("true", "false"))
# A scalar load would declare the constant buffer again as an array of words,
# which uniform buffers only allow with the scalar layout. Load the row.
first = tokens.index("\t\tauto *mul16 = get_constant_mul(index16, 16);", tokens.index("bool ParseContext::build_buffer_load_cbv("))
last = tokens.index("\t}\n\telse if (op.getType().isVectorType())", first)
tokens = tokens[:first] + """\t\tauto *row_type = VectorType::get(4, result_type);
		auto *row = build_dxil_call(DXIL::Op::CBufferLoadLegacy, row_type, row_type,
		                            get_value(descriptor), index16);
		push_instruction(row);

		if (const auto *component = dyn_cast<ConstantInt>(index4))
		{
			inst = context.construct<ExtractValueInst>(
			    result_type, row, Vector<unsigned>{ unsigned(component->getUniqueInteger().getZExtValue()) & 3u });
		}
		else
		{
			Value *value = get_extracted_composite_component(row, 0);
			for (unsigned i = 1; i < 4; i++)
			{
				auto *element = get_extracted_composite_component(row, i);
				auto *match = context.construct<ICmpInst>(ICmpInst::ICMP_EQ, index4, get_constant_uint(i));
				push_instruction(match);
				inst = context.construct<SelectInst>(element, value, match);
				if (i < 3)
					push_instruction(inst);
				value = inst;
			}
		}
""" + tokens[last:]
generate("tokens.cpp", tokens)
