import json
from pathlib import Path
import runpy
from types import SimpleNamespace
import unittest


tools = Path(__file__).resolve().parents[1]
lanes = SimpleNamespace(**runpy.run_path(str(tools / "check-fex-lanes")))
vectors = lanes.vectors
bugs = lanes.ADAPTERS["--smoke-bugs"]


def source(program, **config):
    return f"%ifdef CONFIG\n{json.dumps(config)}\n%endif\n{program}\nhlt".encode()


class CompletionTests(unittest.TestCase):
    def test_requires_no_register_oracle_and_one_final_halt(self):
        for cfg in ({}, {"RegData": {}}):
            raw = source("mov eax, 7", **cfg)
            code, data, output = bugs.fixture(raw)
            self.assertEqual((code, data, output), (["mov eax, 7"], [], {}))
            marker = f"mov rsp, [rip+saved_rsp]\nmov eax, {vectors.COMPLETION:#x}\nret".encode()
            self.assertIn(marker, vectors.probe(code, data, output))
        for invalid in ({"RAX": "1"}, [], None, "", 0):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                bugs.fixture(source("mov eax, 1", RegData=invalid))
        with self.assertRaisesRegex(ValueError, "duplicate"):
            bugs.fixture(raw.replace(b'"RegData":', b'"RegData": {"RAX":"0"}, "RegData":'))
        for program in ("hlt", "", "jmp unknown", "ret", "mov eax, 0\nhlt\nmov ebx, 1"):
            with self.subTest(program=program), self.assertRaises(ValueError):
                bugs.fixture(source(program))

    def test_boundary_map_preserves_tword_width(self):
        raw = source("mov rdx, 0x100000000 + 0x1000\nfld tword [rdx - 10]",
                     MemoryRegions={"0x100000000": "4096"})
        code, _, _ = bugs.fixture(raw)
        self.assertIn("movabs rcx, 0x100000000", code)
        self.assertIn("movabs rdx, 0x1000", code)
        self.assertEqual(code[-2:], ["mov rdx, 4294971392", "fld tbyte PTR [rdx - 10]"])
        self.assertLess(code.index("mapping_ready:"), len(code) - 2)
        with self.assertRaisesRegex(ValueError, "layout"):
            bugs.fixture(raw.replace(b"4096", b"8192"))

    def test_store_stream_keeps_all_addresses_and_wrapping_immediates(self):
        stores = bugs.store_sweep()
        self.assertEqual(len(stores), 65536)
        for i in (0, 1, 63, 64, 32768, 65535):
            self.assertEqual(stores[i], f"mov BYTE PTR [rsp + {0x10000+i}], {(1+(i << 2)) % 256}")
        with self.assertRaisesRegex(ValueError, "store sweep"):
            bugs.fixture(source("mov rsp, 0x200000000\n%rep 5", MemoryRegions={"0x200000000": "0x20000"}))

    def test_only_fixed_instruction_bytes_and_validated_templates(self):
        self.assertEqual(bugs.fixture(source("o64 roundpd xmm0, xmm1, 0"))[0], ["rex.W roundpd xmm0, xmm1, 0"])
        self.assertEqual(bugs.fixture(source("db 0x41\npsignd mm4, mm0"))[0], [".byte 0x41", "psignd mm4, mm0"])
        for line in ("db 0x40\npsignd mm4, mm0", "db 0x0f, 0x18, 0xcc", "%include other", "o64 mov eax, eax, 0",
                     "vperm2f128 ymm1, ymm0, ymm3, 0x99"):
            with self.subTest(line=line), self.assertRaises(ValueError):
                bugs.fixture(source(line))
        with self.assertRaisesRegex(ValueError, "string templates"):
            bugs.fixture(source("rep movsq", MemoryRegions={"0xf0000000": "4096", "0xf1000000": "4096"}))
