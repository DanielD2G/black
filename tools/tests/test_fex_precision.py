import hashlib
import json
import os
from pathlib import Path
import runpy
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock


tools = Path(__file__).resolve().parents[1]
lanes = SimpleNamespace(**runpy.run_path(str(tools / "check-fex-lanes")))
precision = lanes.ADAPTERS["--precision"]


def source(program, reg, data="", **profile):
    config = json.dumps({"RegData": reg, **profile})
    return f"%ifdef CONFIG\n{config}\n%endif\n{program}\nhlt\n{data}".encode()


class PrecisionTests(unittest.TestCase):
    def test_all_registers_retained_including_extended_and_upper_lanes(self):
        registers = {"mm5": ["0x1234", "0x8000"], "rcx": "0x77", "xmm13": ["1", "2", "3", "4"]}
        raw = source("finit\nfld1\nfldz\ndb 0xdd, 0xc9", registers,
                     Env={"FEX_X87REDUCEDPRECISION": "1"})
        self.assertEqual(precision.data_base(raw), 0xe0000000)
        code, data, output = precision.fixture(raw)
        self.assertEqual(output, {"MM5": [0x1234, 0x8000], "RCX": [0x77], "XMM13": [1, 2, 3, 4]})
        self.assertEqual(code[-1], ".byte 0xdd, 0xc9")
        probe = lanes.vectors.probe(code, data, output)
        self.assertIn(b"fxsave [rip+state]", probe)
        self.assertIn(b"vmovdqu [rip+actual+24], ymm13", probe)
        self.assertEqual(probe.count(b"jne done"), 7)

    def test_fixed_memory_and_fraction_bits_are_exact(self):
        raw = source("mov rdx, (0x100000000 + 0x1000 - 16)\nfld tword [rel .v]", {"RDX": "42"},
                     ".v: dq (1 << 63) | 1\ndw 0x7777", MemoryRegions={"0x100000000": "4096"})
        code, data, output = precision.fixture(raw)
        self.assertEqual(precision.data_base(raw), 0x100000000)
        self.assertEqual(code[0], f"mov rdx, {0x100000ff0}")
        self.assertEqual(data, ["input_0:", ".quad 0x8000000000000001", ".short 0x7777"])
        self.assertEqual(output, {"RDX": [42]})
        with self.assertRaisesRegex(ValueError, "unknown memory"):
            precision.fixture(raw.replace(b"4096", b"8192"))

    def test_multiple_stops_preserve_both_branch_results(self):
        raw = source("test ah, 041h\njp good\nmov rax, 0\nhlt\ngood:\nmov rax, 1", {"RAX": "0"})
        code, _, _ = precision.fixture(raw)
        self.assertEqual(code, ["test ah, 65", "jp branch_3", "mov rax, 0", "jmp branch_5",
                                "branch_3:", "mov rax, 1", "branch_5:"])

    def test_packed_reciprocal_preserves_modrm_selector_and_source(self):
        for name, selector in [("pfrcpv", 0x86), ("pfrsqrtv", 0x87)]:
            raw = source(f"{name} mm6, [rel input]", {"MM6": "0"}, "input: dq 0")
            code, _, _ = precision.fixture(raw)
            self.assertEqual(code, [".byte 0x0f, 0x0f, 53", ".long input_0 - . - 5", f".byte {selector}"])

    def test_rejects_untrusted_directives_unchecked_profiles_and_empty_results(self):
        for line in ("db 0x0f, 0x05", "db 0xdc, 0xd1, 0x90", "cpuid | ret",
                     "xrstor [rax]", '%include "other.mac"', "hlt", "pfrcpv mm1, [rel missing]"):
            with self.subTest(line=line), self.assertRaises(ValueError):
                precision.fixture(source(line, {"RAX": "1"}))
        with self.assertRaises(ValueError):
            precision.fixture(source("fldz", {"RAX": "1"}, Env={"OTHER_MODE": "1"}))
        with self.assertRaises(ValueError):
            precision.fixture(source("fldz", {}))

    def test_helpers_are_verified_and_inputs_are_independent_of_expected_data(self):
        with tempfile.TemporaryDirectory() as tmp:
            folder = Path(tmp) / "Includes"
            folder.mkdir()
            helper = folder / "xsave_macros.mac"
            body = b"%macro define_xmm_data_section 0\n.sample: dq 0x8765\n%endmacro\n"
            helper.write_bytes(body)
            directory = os.open(tmp, os.O_DIRECTORY)
            self.addCleanup(os.close, directory)
            raw = source('%define IS_AVX\n%include "xsave_macros.mac"\nset_up_xmm_state .sample\n'
                         "xsave [rsp]\nxrstor [rsp]", {"XMM1": ["1", "2", "3", "4"]},
                         "define_xmm_data_section", HostFeatures=["AVX"])
            fixtures = {"state.asm": raw}
            with mock.patch.dict(precision.HELPERS, {helper.name: hashlib.sha256(body).hexdigest()}, clear=True):
                precision.prepare(directory, lanes.read_regular, fixtures)
                code, data, output = precision.fixture(fixtures["state.asm"])
                self.assertEqual(code[15], "vmovaps ymm15, [rip + input_0 + 32 * 15]")
                self.assertEqual(data, ["input_0:", ".quad 0x8765"])
                self.assertEqual(output, {"XMM1": [1, 2, 3, 4]})
                helper.write_bytes(body + b"; changed")
                with self.assertRaisesRegex(ValueError, "unknown xsave_macros"):
                    precision.prepare(directory, lanes.read_regular, {"state.asm": raw})


if __name__ == "__main__":
    unittest.main()
