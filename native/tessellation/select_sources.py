"""Select DXIL-only upstream functions in the build tree. Never edit the snapshot."""
from hashlib import sha256
from pathlib import Path
import sys

src, out = map(Path, sys.argv[1:])
out.mkdir(parents=True, exist_ok=True)
for line in Path(__file__).with_name("upstream.sha256").read_text().splitlines():
    expected, name = line.split("  ", 1)
    if sha256((src / name).read_bytes()).hexdigest() != expected:
        raise SystemExit(f"Unexpected dxil-spirv source: {name}")


def generate(name, data):
    dest = out / name
    if not dest.is_file() or dest.read_text() != data:
        dest.write_text(data)


parser = (src / "llvm_bitcode_parser.cpp").read_text()
first = parser.index("bool LLVMBCParser::parseDXBCBinary(")
last = parser.index("llvm::Module &LLVMBCParser::get_module()", first)
generate("bitcode.cpp", parser[:first] + parser[last:])

names = (src / "dxil_parser.cpp").read_text()
end = names.index("Vector<uint8_t> &DXILContainerParser::get_blob()")
generate("names.cpp", names[:end] + "} // namespace dxil_spv\n")

dispatch = (src / "opcodes/opcodes_dxil_builtins.cpp").read_text()
first = dispatch.index("\t\t// dxil_resources.hpp")
last = dispatch.index("\n\t}\n\n#undef OP", first)
sections = [
    ("OP(LoadInput)", "OP(ExtendedSpirvLoadInput)"),
    ("OP(StoreOutput)", "OP(CreateHandle)"),
    ("// dxil_arithmetic.hpp", "// dxil_compute.hpp"),
    ("OP(PrimitiveID)", "OP(ViewID)"),
    ("// dxil_tessellation.hpp", "// dxil_waveops.hpp"),
]
body = []
for start, stop in sections:
    a = dispatch.index(start, first, last)
    b = dispatch.index(stop, a, last)
    body.append("\t\t" + dispatch[a:b].rstrip())
dispatch = dispatch[:first] + "\n".join(body) + dispatch[last:]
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
