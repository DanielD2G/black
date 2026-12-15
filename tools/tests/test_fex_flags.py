import hashlib
from pathlib import Path
import runpy
import shutil
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock


tools = Path(__file__).resolve().parents[1]
lanes = SimpleNamespace(**runpy.run_path(str(tools / "check-fex-lanes")))
vectors = lanes.vectors
flags = lanes.ADAPTERS["--flags"]
words = (0x1111222233334444, 0x5555666677778888, 0x9999aaaabbbbcccc, 0xddddeeeeffff0000)
assembler = shutil.which("x86_64-w64-mingw32-as")
nm = shutil.which("x86_64-w64-mingw32-nm")


class FlagTests(unittest.TestCase):
    def test_all_32_inputs_and_checks(self):
        for size in (8, 16):
            program = flags.matrix(size, words)
            self.assertEqual(program.count("inc r13"), 32)
            self.assertEqual(program.count(f"cmpxchg{size}b [rip+temp_data]"), 32)
            self.assertEqual(program.count("and rbx, ~0x202"), 32)
            self.assertEqual(program.count("ret"), 65)
            self.assertEqual(program.count("lea r14, [rip+flat_end]"), 1)
            for i in range(32):
                expected = sum((1 << bit) for j, bit in enumerate((7, 4, 2, 0, 6)) if i & (1 << j))
                stop = program.index(f"all_ok_{i}:")
                start = program.index(f"all_ok_{i-1}:") + 1 if i else program.index("inc r13")
                case = program[start:stop]
                self.assertEqual(case[1:4], [f"mov eax, {expected}", "push rax", "popfq"])
                self.assertEqual(case[-3:], [f"cmp rbx, {expected}", f"je all_ok_{i}", "ret"])
                self.assertIn(("jnz" if i >= 16 else "jz") + f" z_ok_{i}", case)
                if size == 8:
                    self.assertIn("mov edx, 0x11112222" if i >= 16 else "mov edx, 0x9999aaaa", case)
                else:
                    self.assertIn(f"movabs rdx, {words[1 if i >= 16 else 3]:#x}", case)

    def test_expected_address_does_not_control_generated_code(self):
        keys = ("LOW", "HIGH", "INCORRECT_LOW", "INCORRECT_HIGH")
        body = "\n".join(f"%define DATA_{k} {v:#018x}" for k, v in zip(keys, words)).encode()
        raw = b'%ifdef CONFIG\n{"RegData":{"R13":"32","R14":"123","R15":"1"}}\n%endif\n' + body
        with mock.patch.dict(flags.PROGRAMS, {hashlib.sha256(body).hexdigest(): 8}, clear=True):
            code, data, output = flags.fixture(raw)
            self.assertEqual(output, {"R13": [32], "R14": [123], "R15": [1]})
            self.assertEqual(data, flags.matrix(8, words))
            self.assertEqual(flags.fixture(raw.replace(b"123", b"456"))[:2], (code, data))
            for invalid in (raw + b"\nret", raw.replace(b'"R14":"123",', b""),
                            raw.replace(b'"R14":', b'"R14":"0","R14":')):
                with self.assertRaises(ValueError):
                    flags.fixture(invalid)

    @unittest.skipUnless(assembler and nm, "MinGW binutils unavailable")
    def test_flat_symbols_match_both_end_addresses(self):
        for size, end in ((8, 0x10c74), (16, 0x10dd4)):
            source = vectors.probe(["nop"], flags.matrix(size, words), {"R14": [end]})
            with tempfile.TemporaryDirectory() as work:
                subprocess.run([assembler, "--fatal-warnings", "-o", "test.o"], input=source, cwd=work, check=True)
                symbols = subprocess.check_output([nm, "test.o"], cwd=work, text=True)
            addrs = {name: int(addr, 16) for addr, kind, name in (row.split() for row in symbols.splitlines())
                     if kind.lower() == "d"}
            self.assertEqual(0x10000 + addrs["flat_end"] - addrs["flat_start"], end)
            self.assertEqual(addrs["temp_data"] - addrs["flat_start"], 4096)
