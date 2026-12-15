import json
from pathlib import Path
import runpy
from types import SimpleNamespace
import unittest


tools = Path(__file__).resolve().parents[1]
lanes = SimpleNamespace(**runpy.run_path(str(tools / "check-fex-lanes")))
vectors = lanes.vectors
root = lanes.ADAPTERS["--root"]


def source(code, **config):
    config.setdefault("RegData", {"RAX": "1"})
    return f"%ifdef CONFIG\n{json.dumps(config)}\n%endif\n{code}\nhlt".encode()


class RootTests(unittest.TestCase):
    def test_masks_never_remove_explicit_results(self):
        raw = source("mov eax, 17", RegData={"RAX": "17", "XMM6": ["1", "2", "3", "4"],
                                            "MM7": ["0xa", "0xffff"]}, Ignore=["RAX", "RDX"])
        code, data, output = root.fixture(raw)
        self.assertEqual(output, {"RAX": [17], "XMM6": [1, 2, 3, 4], "MM7": [10, 65535]})
        probe = vectors.probe(code, data, output)
        self.assertEqual(probe.count(b"jne done"), 7)
        self.assertIn(b"vmovdqu [rip+actual+8], ymm6", probe)
        self.assertIn(b"fxsave [rip+state]", probe)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            root.fixture(raw.replace(b'"RAX": "17"', b'"RAX": "17", "RAX": "18"'))

    def test_little_endian_initializers_and_absolute_addresses(self):
        raw = source("mov rax, [abs 0x7FFF_F000]", MemoryRegions={"0x7FFFF000": "4096"},
                     MemoryData={"0x7FFFF000": "01 23 45 67 89 ab cd ef"})
        code, _, output = root.fixture(raw)
        self.assertIn("movabs rcx, 0x7fff0000", code)
        self.assertIn("movabs rax, 0xefcdab8967452301", code)
        self.assertIn("mov QWORD PTR [0x7FFFF000], rax", code)
        self.assertIn("mov rax, [0x7ffff000]", code)
        self.assertEqual(output, {"RAX": [1]})
        narrow = source("mov rax, [abs 0x10000000]", MemoryRegions={"0x10000000": "4096"},
                        MemoryData={"0x10000000": "12 34 56 78"})
        self.assertIn("mov DWORD PTR [0x10000000], 0x78563412", root.fixture(narrow)[0])
        for invalid in (raw.replace(b"4096", b"8192"), raw.replace(b"cd ef", b"cd 0g"),
                        raw.replace(b" ef", b""), narrow.replace(b"12 34", b"12 34 00")):
            with self.assertRaises(ValueError):
                root.fixture(invalid)

    def test_calls_and_halts_retain_code_labels(self):
        raw = source("mov rsp, 0xe8000000\ncall f\nlea rbx, [rel f]\ncall rbx\nhlt\nf:\nmov eax, 1\nret")
        code = root.fixture(raw)[0]
        self.assertIn("movabs rcx, 0xe7ff0000", code)
        self.assertEqual(code[-8:], ["call branch_5", "lea rbx, [rip + branch_5]", "call rbx", "jmp capture",
                                     "branch_5:", "mov eax, 1", "ret", "capture:"])

    def test_stos_prefixes_survive_and_map_scratch(self):
        for op in ("rep stosq", "repne stosw"):
            code = root.fixture(source("mov rdi, 0xe8000000\n" + op,
                                       MemoryRegions={"0x100000000": "4096"}))[0]
            self.assertEqual(code.count("call QWORD PTR [rip+__imp_VirtualAlloc]"), 2)
            self.assertIn("movabs rcx, 0xe8000000", code)
            self.assertEqual(code[-2], op)

    def test_rejects_free_directives_names_and_ambiguous_profiles(self):
        for line in ("db 0xc3", "x:\nx:\nret", "call unknown", "jmp [rax]", "mov rax, [abs 1]",
                     "mov eax, 1\nhlt\n.include test", "%assign i 0\n%rep 256\nret\n%endrep"):
            with self.subTest(line=line), self.assertRaises(ValueError):
                root.fixture(source(line))
        for cfg in ({"Ignore": ["RAX"]}, {"Match": "None"}, {"RegData": {}}, {"HostFeatures": ["AFP"]}):
            with self.subTest(cfg=cfg), self.assertRaises(ValueError):
                root.fixture(source("mov eax, 1", **cfg))
