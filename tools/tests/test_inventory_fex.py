from collections import Counter
import importlib.util
import os
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch


spec = importlib.util.spec_from_file_location("inventory_fex", Path(__file__).resolve().parents[1] / "inventory_fex.py")
inventory = importlib.util.module_from_spec(spec)
spec.loader.exec_module(inventory)


class FexTableTests(unittest.TestCase):
    def test_extra_diagnostics_require_exact_paths_outcomes_and_replays(self):
        option = "--precision-diff"
        rows = [dict(file="unittests/ASM/" + name, lanes="excluded")
                for name in inventory.EXTRA_DIAGNOSTICS[option]]
        output = ("unsupported '3DNow/86.asm' 0xc000001d\nunsupported '3DNow/87.asm' 0xc000001d\n"
                  "mismatch '3DNow/96.asm' MM0 expected 0x7f8000007f800000, replay 0x7f7fffff7f7fffff\n"
                  "mismatch '3DNow/97.asm' MM4 expected 0x7f8000007f800000, replay 0x7f7fffff7f7fffff\n"
                  "total=4 passed=0 mismatch=2 unsupported=2 skipped=0 rejected=0 error=0\n")
        for case in (output.replace("87.asm", "86.asm"), output.replace("0xc000001d", "0xc0000005"),
                     output.replace("replay", "unknown"), output.replace("passed=0", "passed=1")):
            with self.assertRaises(ValueError):
                inventory.record_extra_differences([row.copy() for row in rows], option, case, 1)
        inventory.record_extra_differences(rows, option, output, 1)
        self.assertEqual([row["result"] for row in rows], ["unsupported"] * 2 + ["mismatch"] * 2)
        with self.assertRaises(ValueError):
            inventory.record_extra_differences(rows, option, output, 1)

    def test_diagnostics_are_replayed_without_promoting_or_hiding_cases(self):
        rows = [dict(file=f"unittests/ASM/{i}.asm", result="passed") for i in range(82)]
        output = "".join(f"passed '{i}.asm' 1 qwords\n" for i in range(82))
        for name in sorted(inventory.DIAGNOSTICS):
            rows.append(dict(file="unittests/ASM/" + name, lanes="excluded"))
            output += f"mismatch '{name}' RAX expected 0x1234, replay 0xabcd\n"
        output += "total=90 passed=82 mismatch=8 unsupported=0 skipped=0 rejected=0 error=0\n"
        inventory.record_differences(rows, output, 1)
        self.assertEqual(Counter(row["result"] for row in rows), {"passed": 82, "mismatch": 8})
        self.assertIn("expected 0x1234, replay 0xabcd", rows[-1]["evidence"])
        for text, code in [(output, 0), (output.replace("A6.asm", "new.asm"), 1),
                           (output.replace("0.asm'", "other.asm'", 1), 1),
                           (output.replace("unsupported=0", "unsupported=1"), 1)]:
            with self.assertRaises(ValueError):
                inventory.record_differences(rows, text, code)

    def test_decode_preserves_generic_label_flags_count_guard_and_position(self):
        source = """constexpr U16U8InfoStruct VEXTable[] = {
          // {0, 1, X86InstInfo{"IGNORE", TYPE_INST, FLAGS_NONE, 0}},
#ifndef _WIN32
          {OPD(1, 0b11, 0x20), 8,
            X86InstInfo{"VTEST{A,B}", TYPE_INST, Sizes(A, B) | FLAGS_MODRM, 1}},
#endif
          {0x30, 4, X86InstInfo{"", TYPE_COPY_OTHER, FLAGS_NONE, 0}},
        };"""
        first, second = inventory._tables(Path("VEXTables.cpp"), source)
        self.assertEqual(first, dict(family="VEX", table="VEXTable", entry="decode",
                                     file="VEXTables.cpp", line=4, opcode="OPD(1, 0b11, 0x20)",
                                     count=8, mode="both", mnemonic="VTEST{A,B}", kind="TYPE_INST",
                                     flags="Sizes(A, B) | FLAGS_MODRM", extra="1", guard="!_WIN32", handler=""))
        self.assertEqual((second["guard"], second["kind"]), ("", "TYPE_COPY_OTHER"))

    def test_dispatch_retains_multiple_rows_per_line_and_configuration(self):
        source = """namespace AVX128 {
          constexpr DispatchTableEntry BaseTable[] {
             {0x22, 1, &Builder::Bind<&Builder::Foo, 3, false>}, {0x23, 1, nullptr},
          };
        }
        namespace AVX256 {
          constexpr DispatchTableEntry BaseTable[] = {
             {0x22, 1, &Builder::Bar},
          };
        }
        constexpr std::array<DispatchTableEntry, 1> X87F80OpTable = {{
          {OPDReg(0xD8, 3) | 0x00, 8,
            &Builder::X87},
        }};"""
        a, b, c, d = inventory._tables(Path("VEXTables.cpp"), source)
        self.assertEqual((a["table"], c["table"]), ("AVX128::BaseTable", "AVX256::BaseTable"))
        self.assertEqual((a["line"], b["line"]), (3, 3))
        self.assertEqual(a["handler"], "&Builder::Bind<&Builder::Foo, 3, false>")
        self.assertEqual(b["handler"], "nullptr")
        self.assertEqual((d["opcode"], d["count"]), ("OPDReg(0xD8, 3) | 0x00", 8))

    def test_mode_by_enum_index_and_pair_order(self):
        source = """enum Test_LUT {
          ENTRY_01,
          ENTRY_MAX,
        };
        constexpr std::array<X86InstInfo[2], ENTRY_MAX> Test_LUT = {{
          {
             {"", TYPE_INVALID, FLAGS_NONE, 0, { .OpDispatch = nullptr }},
             {"FOO", TYPE_INST, FLAGS_NONE, 0, { .OpDispatch = &Builder::Foo }},
          },
        }};"""
        low, high = inventory._tables(Path("BaseTables.cpp"), source)
        self.assertEqual((low["opcode"], low["mode"], low["kind"]), ("ENTRY_01", "32", "TYPE_INVALID"))
        self.assertEqual((high["opcode"], high["mode"], high["handler"]), ("ENTRY_01", "64", "&Builder::Foo"))
        with self.assertRaisesRegex(ValueError, "enum"):
            list(inventory._tables(Path("BaseTables.cpp"), source.replace("ENTRY_01,", "")))

    def test_fails_on_unparsed_entry(self):
        with self.assertRaises(ValueError):
            list(inventory._tables(Path("BaseTables.cpp"), "constexpr U8U8InfoStruct T[] = {{a, b, c}};"))


class LaneInventoryTests(unittest.TestCase):
    def test_scope_parser_outcomes_and_duplicate_names_across_modes(self):
        class Skip(Exception):
            pass

        def read_case(directory, name):
            if name == "skip.asm":
                raise Skip("unhandled form")
            if name == "bad.asm":
                raise ValueError()

        def accept(*args):
            pass

        tool = SimpleNamespace(
            Skip=Skip, read_case=read_case, permutation=accept, arithmetic=accept, gather=accept, mmx=accept,
            PERMUTATIONS={"p.asm": ""}, ARITHMETIC={"a.asm": ""},
            gather_sources=lambda directory: {"g.asm": b""}, mmx_sources=lambda directory: {"MMX/m.asm": b""},
            shift=accept, shift_sources=lambda directory: {"TwoByte/s.asm": b""},
            vectors=SimpleNamespace(SUITES=("--avx", "--differences"), fixture=accept),
            ADAPTERS={}, series_parser=lambda option: accept,
            series_sources=lambda directory, option: {"VEX/v.asm": b""},
        )
        with tempfile.TemporaryDirectory() as folder:
            fex = Path(folder).resolve()
            root = fex / "unittests/ASM"
            for name in ("VEX/p", "VEX/a", "VEX/g", "VEX/v", "VEX/other", "MMX/m", "TwoByte/s", "SSELanePreservation/bad",
                         "SSELanePreservation/skip", "SSELanePreservation/ok", "../32Bit_ASM/VEX/p"):
                path = root / (name + ".asm")
                path.parent.mkdir(parents=True, exist_ok=True)
                path.touch()
            rows = list(inventory._asm(fex, inventory._lanes(root, tool)))
        self.assertEqual(len(rows), 11)
        self.assertEqual({r["selector"] for r in rows if r["lanes"] == "included"},
                         {"default", "--mmx", "--arithmetic", "--gathers", "--permutations", "--shifts", "--avx"})
        self.assertEqual([r["mode"] for r in rows if r["case"] == "p" and r["lanes"] == "excluded"], ["32"])
        self.assertIn("skipped", next(r["evidence"] for r in rows if r["case"] == "skip"))
        self.assertIn("rejected", next(r["evidence"] for r in rows if r["case"] == "bad"))

    @unittest.skipUnless(os.environ.get("BLACK_FEX_ROOT"), "set BLACK_FEX_ROOT for FEX 490bb02f")
    def test_reference_checkout(self):
        root = Path(os.environ["BLACK_FEX_ROOT"])
        with patch("subprocess.Popen", side_effect=AssertionError("external process")):
            data = inventory.collect(root)
        rows, tests = data["fex_tables"], data["fex_asm"]
        self.assertEqual(len({(r["file"], r["table"]) for r in rows}), 42)
        self.assertEqual(Counter(r["selector"] for r in tests),
                         {"default": 231, "--mmx": 96, "--arithmetic": 15, "--gathers": 96,
                          "--permutations": 14, "--shifts": 20, "--avx": 361, "--legacy": 465,
                          "--integer": 357, "--x87": 203, "--x87-f64": 131, "--bugs": 69,
                          "--precision": 37, "--isa": 91, "--more": 12, "--flags": 2,
                          "--widths": 14, "--root": 22, "--smoke": 18, "--smoke-bugs": 11, "": 286})
        self.assertEqual(Counter(r["lanes"] for r in tests), {"included": 2236, "completion": 29, "excluded": 286})
        diagnostics = [r for r in tests if "--differences" in r["evidence"]]
        self.assertEqual(len(diagnostics), 8)
        self.assertTrue(all(r["mode"] == "64" and r["lanes"] == "excluded" for r in diagnostics))
        avx = next(r for r in tests if r["file"] == "unittests/ASM/VEX/vaddpd.asm")
        self.assertRegex(avx["evidence"], r"^tools/fex_vectors\.py:\d+ fixture accepted$")
        self.assertEqual(Counter(r["mode"] for r in tests), {"32": 260, "64": 2291})
        excluded = {r["file"].removeprefix("unittests/ASM/") for r in tests
                    if r["mode"] == "64" and r["lanes"] == "excluded"}
        remaining = excluded - inventory.DIAGNOSTICS - set().union(*inventory.EXTRA_DIAGNOSTICS.values())
        self.assertEqual(remaining, set(inventory.EXCLUSIONS))
        self.assertTrue(all(r["selector"] in inventory.SMOKE for r in tests if r["lanes"] == "completion"))


class CrosswalkTests(unittest.TestCase):
    @staticmethod
    def entry(name, kind="TYPE_INST", mode="both", line=1):
        return dict(mnemonic=name, kind=kind, mode=mode, line=line, file="example.cpp")

    @staticmethod
    def form(name, status="emitted", encoding="Legacy"):
        return dict(mnemonic=name, status=status, encoding=encoding, samples="12", emitted="12")

    def test_aggregate_forms_once_for_repeated_names_and_mixed_tsv_types(self):
        tables = [self.entry("FADD", "TYPE_X87", line="12"), self.entry("FADD", "TYPE_X87", line=2),
                  self.entry("IGNORE", "TYPE_INVALID"), self.entry("", "TYPE_INST")]
        cpu = [self.form("fadd", status) for status in inventory.STATUSES] + [self.form("other")]
        row, = inventory.crosswalk(tables, cpu)
        self.assertEqual((row["match"], row["fex_rows"], row["forms"]), ("exact", 2, 6))
        self.assertEqual([row[s] for s in inventory.STATUSES], [1] * 6)
        self.assertEqual(row["evidence"], "example.cpp:2,example.cpp:12")

    def test_reviewed_aliases_and_encoding_totals(self):
        aliases = {"JZ": "je", "SETNLE": "setg", "CMOVNB": "cmovae", "PREFETCH T0": "prefetcht0",
                   "FWAIT": "wait", "XLAT": "xlatb", "VCMPccSD": "vcmpsd"}
        cpu = [self.form(name) for name in aliases.values() if name != "vcmpsd"]
        cpu.extend([self.form("vcmpsd", "rejected", "EVEX"), self.form("vcmpsd", "emitted", "VEX")])
        rows = inventory.crosswalk([self.entry(name) for name in aliases], cpu)
        self.assertEqual({r["mnemonic"]: r["cpu_mnemonic"] for r in rows if r["match"] == "alias"}, aliases)
        vector = next(r for r in rows if r["mnemonic"] == "VCMPccSD")
        self.assertEqual((vector["encodings"], vector["rejected"], vector["emitted"]), ("EVEX=1,VEX=1", 1, 1))

    def test_no_guessed_expansions_or_matches_outside_mode(self):
        names = ["MOVSD", "CMPSD", "VZERO*", "VFMADD132_S", "VPINSR{D,Q}", "CMPXCHG8B/16B", "JrCXZ"]
        tables = [self.entry(name) for name in names]
        tables += [self.entry("AAA", mode=32), self.entry("ALTINST"), self.entry("PUSH FS"), self.entry("JZ")]
        cpu = [self.form(name) for name in ("movsd", "cmpsd", "vzeroupper", "vfmadd132ss", "vpinsrd",
                                            "cmpxchg8b", "jrcxz", "aaa", "altinst", "push")]
        rows = inventory.crosswalk(tables, cpu)
        self.assertTrue(all(not r["cpu_mnemonic"] and r["forms"] == 0 for r in rows))
        self.assertEqual(Counter(r["match"] for r in rows),
                         {"generic": len(names), "mode32": 1, "reserved": 1, "unmapped": 2})

    def test_reject_new_status_instead_of_silently_dropping_forms(self):
        with self.assertRaisesRegex(ValueError, "unknown CPU status"):
            inventory.crosswalk([self.entry("ADD")], [self.form("add", "new")])


class PinDeltaTests(unittest.TestCase):
    def test_ignore_line_shifts_and_resolve_dispatch_by_opcode(self):
        source = """namespace AVX128 {
           constexpr DispatchTableEntry BaseTable[] = {
             {0x10, 1, &Builder::Old},
           };
        }
        constexpr U16U8InfoStruct VEXTable[] = {
           {0x10, 1, X86InstInfo{"TEST", TYPE_INST, FLAGS_NONE, 0}},
        };"""
        before = list(inventory._tables(inventory.VEX_FILE, source))
        after = list(inventory._tables(inventory.VEX_FILE, "\n" + source.replace("Old", "New")))
        delta, = inventory._vex_delta(before, after)
        self.assertEqual((delta["entry"], delta["change"], delta["mnemonic"]), ("dispatch", "modified", "TEST"))
        self.assertEqual((delta["old_line"], delta["new_line"]), (3, 4))
        self.assertEqual((delta["old_handler"], delta["new_handler"]), ("&Builder::Old", "&Builder::New"))
        with self.assertRaisesRegex(ValueError, "duplicate"):
            list(inventory._vex_delta(before + before, after))

    @unittest.skipUnless(os.environ.get("BLACK_FEX_ROOT"), "set BLACK_FEX_ROOT for both FEX pins")
    def test_reference_delta(self):
        rows = inventory.collect_delta(Path(os.environ["BLACK_FEX_ROOT"]))
        self.assertEqual(Counter((r["entry"], r["change"]) for r in rows), {
            ("decode", "added"): 14, ("dispatch", "added"): 28, ("dispatch", "modified"): 8,
            ("implementation", "modified"): 2, ("asm", "added"): 1, ("asm", "modified"): 1,
        })
        self.assertEqual(len({r["file"] for r in rows}), 5)
        self.assertTrue(all(r["new_blob"] != r["old_blob"] for r in rows))
        self.assertTrue(all(r["mnemonic"] for r in rows if r["entry"] in ("decode", "dispatch")))
        self.assertEqual(len({tuple(r) for r in rows}), 1)


if __name__ == "__main__":
    unittest.main()
