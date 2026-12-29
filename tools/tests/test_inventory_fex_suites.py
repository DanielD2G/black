from hashlib import sha1
import importlib.util
from pathlib import Path
import unittest
from unittest.mock import patch


spec = importlib.util.spec_from_file_location(
    "inventory_fex_suites", Path(__file__).resolve().parents[1] / "inventory_fex_suites.py")
suites = importlib.util.module_from_spec(spec)
spec.loader.exec_module(suites)


class FexSuitesTests(unittest.TestCase):
    def collect(self, files, data=b""):
        oid = sha1(f"blob {len(data)}\0".encode() + data).hexdigest()
        tree = b"".join(f"100644 blob {oid}\t{file}\0".encode() for file in files)
        with patch.object(suites.subprocess, "check_output", return_value=tree) as git:
            with patch.object(Path, "read_bytes", return_value=data):
                rows = suites.collect(Path("FEX"))
        git.assert_called_once()
        self.assertIn("ls-tree", git.call_args.args[0])
        self.assertIn("490bb02f6e6b7b50f17049e5bb254bd5a6a2b779", git.call_args.args[0])
        self.assertEqual(git.call_args.kwargs["env"]["GIT_NO_LAZY_FETCH"], "1")
        self.assertTrue(all(isinstance(value, str) for row in rows for value in row.values()))
        self.assertTrue(all(list(row) == list(rows[0]) for row in rows))
        return rows

    def test_only_asm_fixtures_are_omitted(self):
        rows = self.collect([
            "unittests/ASM/dir/foo.asm",
            "unittests/32Bit_ASM/bar.asm",
            "unittests/ASM/Disabled_Tests_ARMv8.4",
            "unittests/Example.asm",
            "FEXCore/unittests/Emitter/ALU_Tests.cpp",
            "unittests/FEXLinuxTests/tests/signal/test.32.cpp",
            "unittests/FEXLinuxTests/tests/smc/foo.64.cpp",
            "unittests/FEXMingwTests/tests/signal/foo.cpp",
            "unittests/POSIX/CMakeLists.txt",
            "unittests/InstructionCountCI/CMakeLists.txt",
        ])
        self.assertEqual([(r["status"], r["mode"]) for r in rows], [
            ("reference", ""), ("reference", ""), ("adapt", ""),
            ("separate", "32"), ("evaluate", "64"), ("evaluate", "32/64"),
            ("external", ""), ("infrastructure", ""),
        ])
        self.assertTrue(all(r["cases"] == "" for r in rows))

    def test_count_entries_including_skips_and_multi_instruction_sequences(self):
        row, = self.collect(["unittests/InstructionCountCI/nested/suite.json"], b'''{
          "Features":{"EnabledHostFeatures":["AFP","FLAGM"],"Env":{"FEX_TEST":1}},
          "Instructions":{"A":{"x86Insts":["A","B"]},"B":{"Skip":"yes"},"C":{"Skip":"NO"}}
        }''')
        self.assertEqual((row["mode"], row["cases"], row["skipped"]), ("64", "3", "1"))
        self.assertEqual((row["enabled"], row["env"]), ("AFP,FLAGM", "FEX_TEST=1"))
        row, = self.collect(["unittests/InstructionCountCI/other.json"],
                            b'{"Features":{"Bitness":32},"Instructions":{}}')
        self.assertEqual((row["status"], row["cases"]), ("separate", "0"))

    def test_reject_modified_fixture(self):
        with self.assertRaisesRegex(ValueError, "does not match"):
            suites._counts(b'{"Instructions":{}}', "0" * 40, "changed.json")
