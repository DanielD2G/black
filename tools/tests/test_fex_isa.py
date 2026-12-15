import json
from pathlib import Path
import runpy
from types import SimpleNamespace
import unittest


tools = Path(__file__).resolve().parents[1]
lanes = SimpleNamespace(**runpy.run_path(str(tools / "check-fex-lanes")))
isa = lanes.ADAPTERS["--isa"]


def source(program, data="", **config):
    config.setdefault("RegData", {"RAX": "1"})
    return f"%ifdef CONFIG\n{json.dumps(config)}\n%endif\n{program}\nhlt\n{data}".encode()


class IsaTests(unittest.TestCase):
    def test_duplicate_registers_require_identical_full_vectors(self):
        regs = [(f"XMM{i}", ["0", "1", "2", str(i)]) for i in (1, 2, 1, 2, 3, 4)]
        pairs = ", ".join(f'"{reg}": {json.dumps(values)}' for reg, values in regs)
        raw = source("vpxor ymm3, ymm2, ymm1").replace(b'"RAX": "1"', pairs.encode())
        code, data, output = isa.fixture(raw)
        self.assertEqual(output, {name: list(map(int, values)) for name, values in regs})
        self.assertEqual(lanes.vectors.probe(code, data, output).count(b"jne done"), 16)
        for changed in (raw.replace(b'"2", "1"', b'"2", "9"', 1), raw.replace(b', "2", "1"', b'')):
            with self.assertRaisesRegex(ValueError, "duplicate"):
                isa.fixture(changed)

    def test_rip_relative_vex_load_relocated_only_at_the_expected_displacement(self):
        raw = source("db 0xc4, 0xe2, 0x79, 0xb1, 0x05, 0xa7, 0x0f, 0, 0",
                     ".data: dq 0", RegData={"XMM0": ["1", "2", "3", "4"]})
        code, data, output = isa.fixture(raw)
        self.assertEqual(code, [".byte 196,226,121,177,5", ".long input_0 + 0 - . - 4"])
        self.assertEqual(data, ["input_0:", ".quad 0x0"])
        self.assertEqual(output, {"XMM0": [1, 2, 3, 4]})
        with self.assertRaisesRegex(ValueError, "displacement"):
            isa.fixture(raw.replace(b"0xa7", b"0xab"))

    def test_address_overrides_and_scratch_layouts(self):
        raw = source("db 0x67\nscasb")
        self.assertEqual(isa.fixture(raw)[0], [".byte 103", "scasb"])
        self.assertEqual(isa.data_base(raw), 0xe0000000)
        self.assertEqual(isa.data_base(source("mov r15w, word [r15 + 15]")), 0x14000)
        self.assertEqual(isa.data_base(source("clzero", HostFeatures=["CLZERO"])), 0xe8000000)
        scratch = source("mov eax, 1", MemoryRegions={"0x10000000": "4096"})
        self.assertEqual(isa.data_base(scratch), 0x10000000)
        self.assertEqual(isa.fixture(scratch)[2], {"RAX": [1]})
        with self.assertRaisesRegex(ValueError, "scratch"):
            isa.fixture(scratch.replace(b"4096", b"8192"))

    def test_rejects_unrecognized_bytes_directives_and_registers(self):
        with self.assertRaises(ValueError):
            isa.expand(["%assign swizzle 0"])
        for program in ("syscall", "db 0x0f, 0x05", "db 0x67\ncpuid", "dd 0x11223344",
                        '%include "unknown.mac"', "jmp missing", "jmp .z\n.z:\n.z:"):
            with self.subTest(program=program), self.assertRaises(ValueError):
                isa.fixture(source(program))
        for cfg in ({"RegData": {}}, {"RegData": {"XMM0": ["1"]}}, {"HostFeatures": ["Unknown"]}):
            with self.subTest(config=cfg), self.assertRaises(ValueError):
                isa.fixture(source("mov eax, 1", **cfg))
