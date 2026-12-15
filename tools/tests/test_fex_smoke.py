import json
import os
from pathlib import Path
import runpy
from types import SimpleNamespace
import unittest


tools = Path(__file__).resolve().parents[1]
lanes = SimpleNamespace(**runpy.run_path(str(tools / "check-fex-lanes")))
smoke = lanes.ADAPTERS["--smoke"]


def source(body, **config):
    return f"%ifdef CONFIG\n{json.dumps(config)}\n%endif\n{body}\nhlt\n".encode()


class CompletionTests(unittest.TestCase):
    def test_no_register_snapshots_or_comparisons(self):
        for config in ({}, {"RegData": {}}):
            code, data, output = smoke.fixture(source("mov rcx, -1\npause", **config))
            self.assertEqual((code, data, output), (["mov rcx, -1", "pause"], [], {}))
            asm = lanes.vectors.probe(code, data, output)
            marker = f"mov eax, {lanes.vectors.COMPLETION:#x}".encode()
            self.assertLess(asm.index(b"pause"), asm.index(marker))
            self.assertNotIn(b"[rip+actual+", asm)
            self.assertNotIn(b"jne done", asm)

    def test_rejects_register_values_or_ambiguous_programs(self):
        for value in ({"RAX": "0"}, {"XMM0": []}, [], None, False):
            with self.subTest(value=value), self.assertRaises(ValueError):
                smoke.fixture(source("emms", RegData=value))
        for body in ("hlt\nemms", "fnop\nhlt", "db 0x90", "emms\nret", "%include x.mac", "rdtscp"):
            with self.subTest(body=body), self.assertRaises(ValueError):
                smoke.fixture(source(body))
        with self.assertRaises(ValueError):
            smoke.fixture(source("fwait").replace(b"{}", b'{"RegData": {}, "RegData": {}}'))
        with self.assertRaises(ValueError):
            smoke.fixture(source("emms") + b"nop")

    def test_profiles_apply_only_to_their_instructions(self):
        self.assertEqual(smoke.fixture(source("rdtscp", HostFeatures=["Linux"]))[0], ["rdtscp"])
        self.assertEqual(smoke.fixture(source("femms", HostFeatures=["3DNOW"]))[0], ["femms"])
        for config in ({"HostFeatures": ["Linux"]}, {"Env": {"FEX_X87REDUCEDPRECISION": "1"}}):
            with self.assertRaises(ValueError):
                smoke.fixture(source("lfence", **config))


@unittest.skipUnless(os.environ.get("BLACK_FEX_ROOT"), "set BLACK_FEX_ROOT for FEX 490bb02f")
class PinnedCompletionTests(unittest.TestCase):
    def setUp(self):
        root = Path(os.environ["BLACK_FEX_ROOT"]) / "unittests/ASM"
        fd = os.open(root, os.O_DIRECTORY | os.O_NOFOLLOW)
        self.addCleanup(os.close, fd)
        self.pinned = lanes.series_sources(fd, "--smoke")

    def test_all_sources_have_empty_or_absent_regdata(self):
        self.assertEqual(len(self.pinned), 18)
        for name, raw in self.pinned.items():
            header = raw.decode("ascii").partition("%endif")[0]
            config = json.loads(header.removeprefix("%ifdef CONFIG\n"))
            self.assertEqual(config.get("RegData", {}), {}, name)
            code, data, output = smoke.fixture(raw)
            self.assertTrue(code, name)
            self.assertEqual((data, output), ([], {}), name)
            self.assertFalse(any("%" in line or line == "hlt" for line in code))
            if name.startswith("X87_F64/"):
                regular = name.replace("X87_F64/", "X87/").replace("_F64.asm", ".asm")
                self.assertEqual(smoke.fixture(self.pinned[regular])[0], code)

    def test_prefetch_preserves_repetitions_prefixes_and_reserved_fields(self):
        code = smoke.fixture(self.pinned["Secondary/Prefetch.asm"])[0]
        hints = [f"prefetch{hint} [rax]" for hint in ("nta", "t0", "t1", "t2")]
        expected = ["mov rax, 0xe0000000", *hints]
        for prefix in ("0x66", "0xf2", "0xf3"):
            for _ in range(4):
                for hint in hints:
                    expected.extend([f".byte {prefix}", hint])
        for opcode in ("0x18", "0xd"):
            for prefix in ("", "0x66, ", "0xf2, ", "0xf3, "):
                expected.extend(f".byte {prefix}0xf, {opcode}, {index << 3:#x}" for index in range(8))
        self.assertEqual(code, expected)

    def test_long_nop_and_both_x87_stores(self):
        nop = smoke.fixture(self.pinned["OpSize/15_BYTE.asm"])[0]
        self.assertEqual(len(nop), 1)
        self.assertEqual([int(x, 0) for x in nop[0].removeprefix(".byte ").split(",")],
                         [0x66] * 6 + [0x2e, 0x0f, 0x1f, 0x84] + [0] * 5)
        code = smoke.fixture(self.pinned["X87/StoreAtBoundary.asm"])[0]
        self.assertEqual(code.count("call QWORD PTR [rip+__imp_VirtualAlloc]"), 1)
        self.assertEqual(code[-5:], [f"mov rdx, {0x100001000}", "fld tbyte PTR [rdx - 16]",
                                    "fld tbyte PTR [rdx - 16]", "fstp tbyte PTR [rdx - 10]", "fbstp [rdx - 10]"])

    def test_rejects_modified_encodings_and_page_size(self):
        for name, old, new in (("OpSize/15_BYTE.asm", b"0x66", b"0x90"),
                               ("Secondary/Prefetch.asm", b"0x66", b"0x90"),
                               ("X87/StoreAtBoundary.asm", b"4096", b"8192")):
            with self.subTest(name=name), self.assertRaises(ValueError):
                smoke.fixture(self.pinned[name].replace(old, new, 1))


if __name__ == "__main__":
    unittest.main()
