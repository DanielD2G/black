import contextlib
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock


tool = SimpleNamespace(**runpy.run_path(str(Path(__file__).resolve().parents[1] / "check-fex-lanes")))
vectors = tool.vectors


def fixture(program, reg, data=""):
    return (f"%ifdef CONFIG\n{json.dumps({'RegData': reg})}\n%endif\n{program}\nhlt\n{data}").encode()


class SeriesTests(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory())).resolve()
        self.asm = self.root / "unittests/ASM"
        (self.asm / "Primary").mkdir(parents=True)
        self.directory = os.open(self.asm, os.O_DIRECTORY)
        self.addCleanup(os.close, self.directory)
        self.first = self.asm / "Primary/a.asm"
        self.last = self.asm / "Primary/b.asm"
        self.first.write_bytes(fixture("mov rax, 1", {"RAX": "1"}))
        self.last.write_bytes(fixture("mov rdx, 2", {"RDX": "2"}))
        self.pin("--integer", {"Primary": "a b"}, [self.first, self.last])

    def pin(self, option, groups, paths):
        digest = hashlib.sha256()
        for path in paths:
            digest.update(path.relative_to(self.asm).as_posix().encode() + b"\0")
            digest.update(hashlib.sha256(path.read_bytes()).digest())
        self.enterContext(mock.patch.dict(vectors.SUITES, {option: (groups, digest.hexdigest())}))

    def run_tool(self, option):
        return tool.main(["--fex", str(self.root), "--black", "/bin/echo", option, "--strict"])

    def test_nested_sources_reject_intermediate_symlinks_and_parent_references(self):
        sub = self.asm / "Primary" / "nested"
        sub.mkdir()
        case = sub / "a.asm"
        case.write_bytes(self.first.read_bytes())
        self.pin("--integer", {"Primary/nested": "a"}, [case])
        self.assertEqual(tool.series_sources(self.directory, "--integer"),
                         {"Primary/nested/a.asm": case.read_bytes()})
        self.first.parent.rename(self.root / "other")
        self.first.parent.symlink_to(self.root / "other")
        with self.assertRaises(OSError):
            tool.series_sources(self.directory, "--integer")
        with self.assertRaisesRegex(ValueError, "invalid group"):
            tool.open_group(self.directory, "../other")

    def test_fixed_profiles_and_bug_memory_setup(self):
        self.assertEqual(tool.fixed_layout(0xe0000000, False), (vectors.LINK_OPTIONS, ()))
        self.assertEqual(tool.fixed_layout(0x14000, False)[0][1], "0x10000")
        self.assertEqual(tool.fixed_layout(0xe0000000, True)[1], ("-lkernel32",))
        with self.assertRaises(ValueError):
            tool.fixed_layout(0x1234, False)
        bugs = tool.ADAPTERS["--bugs"]
        setup = bugs.setup({"MemoryRegions": {"0x500000000": "0x100000000"}}, [])
        self.assertEqual(setup.count("call QWORD PTR [rip+__imp_VirtualAlloc]"), 3)
        self.assertEqual(setup.count("jne mapping_failed"), 3)
        self.assertEqual((setup[0], setup[-1]), ("pushfq", "popfq"))
        self.assertIn("movabs rcx, 0x5fffff000", setup)
        for config in ({"MemoryRegions": {"0x500000000": "8192"}},
                       {"MemoryData": {"0x100000000": "0x0000000000000000"}},
                       {"MemoryRegions": {"0x100000000": "4096"}, "MemoryData": {"0x100000000": "0"}}):
            with self.assertRaises(ValueError):
                bugs.setup(config, [])

    def test_completion_marker_cannot_satisfy_a_register_check(self):
        code = vectors.probe(["pause"], [], {})
        self.assertIn(b"mov rsp, [rip+saved_rsp]\nmov eax, 0x424c434b\nret", code)
        run = subprocess.CompletedProcess([], 0, stdout=b"returned 0x424c434b\n")
        self.assertEqual(tool.classify(run, {})[0], "completed")
        self.assertEqual(tool.classify(run, {"RAX": [0]})[0], "error")
        run.stdout = b"returned 0x0\n"
        self.assertEqual(tool.classify(run, {})[0], "error")
        run.stdout = b"returned 0x424c434b\nreturned 0x424c434b\n"
        self.assertEqual(tool.classify(run, {})[0], "error")
        with self.assertRaises(ValueError):
            vectors.probe(["pause"], [], {}, report=1)

    def test_entire_set_is_verified_before_first_subprocess(self):
        first, last = self.first.read_bytes(), self.last.read_bytes()
        (self.asm / "Primary/other.asm").write_text("ret")
        self.assertEqual(tool.series_sources(self.directory, "--integer"),
                         {"Primary/a.asm": first, "Primary/b.asm": last})
        self.first.write_bytes(last)
        self.last.write_bytes(first)
        with self.assertRaisesRegex(ValueError, "unknown --integer fixtures"):
            tool.series_sources(self.directory, "--integer")
        self.first.write_bytes(first)
        self.last.write_bytes(last + b"; edited")
        with mock.patch.object(tool.shutil, "which", return_value="/bin/echo"), \
                mock.patch.object(subprocess, "run") as run, contextlib.redirect_stderr(io.StringIO()):
            with self.assertRaises(SystemExit):
                self.run_tool("--integer")
            run.assert_not_called()

    def test_no_redirects_or_oversized_inputs(self):
        self.last.write_bytes(b"x" * 32769)
        with self.assertRaisesRegex(ValueError, "too large"):
            tool.series_sources(self.directory, "--integer")
        self.last.unlink()
        self.last.symlink_to(self.first)
        with self.assertRaises(OSError):
            tool.series_sources(self.directory, "--integer")
        (self.asm / "Primary").rename(self.asm / "other")
        (self.asm / "Primary").symlink_to("other", target_is_directory=True)
        with self.assertRaises(OSError):
            tool.series_sources(self.directory, "--integer")
        with self.assertRaises(ValueError):
            tool.series_sources(self.directory, "--other")

    def test_f64_compares_exact_register_bits_and_rejects_other_profiles(self):
        base = fixture("mov rax, 1", {"RAX": "0x8000000000000000"})
        raw = base.replace(b'{"RegData"', b'{"Env":{"FEX_X87REDUCEDPRECISION":"1"},"RegData"')
        self.assertEqual(vectors.f64_fixture(raw), vectors.fixture(base))
        with self.assertRaises(ValueError):
            vectors.fixture(raw)
        for source in (base, raw.replace(b'"1"', b'"0"'), raw.replace(b'"1"', b'"1","UNKNOWN":"1"')):
            with self.assertRaisesRegex(ValueError, "unexpected x87 profile"):
                vectors.f64_fixture(source)

    def test_x87_helper_is_pinned_separately(self):
        (self.asm / "X87").mkdir()
        (self.asm / "Includes").mkdir()
        path = self.asm / "X87/precision_test_fadd.asm"
        path.write_bytes(self.first.read_bytes())
        self.pin("--x87", {"X87": "precision_test_fadd"}, [path])
        helper = self.asm / "Includes/x87cw.mac"
        helper.write_text("%include 'external'")
        with self.assertRaisesRegex(ValueError, "unknown x87 helper"):
            tool.series_sources(self.directory, "--x87")
        helper.unlink()
        helper.symlink_to(path)
        with self.assertRaises(OSError):
            tool.series_sources(self.directory, "--x87")

    def test_mismatch_is_still_a_failure_after_replay(self):
        success = subprocess.CompletedProcess([], 0, b"returned 0x0\n")
        mismatch = subprocess.CompletedProcess([], 0, b"returned 0x1\n")
        calls = [success, success, mismatch, success, success, success, success, success, success]
        with mock.patch.object(tool.shutil, "which", return_value="/bin/echo"), \
                mock.patch.object(subprocess, "run", side_effect=calls) as run, \
                contextlib.redirect_stdout(io.StringIO()) as stream:
            self.assertEqual(self.run_tool("--integer"), 1)
        self.assertIn("RAX expected 0x0000000000000001, replay 0x0000000000000000", stream.getvalue())
        self.assertIn("total=2 passed=1 mismatch=1", stream.getvalue())
        self.assertIn(".data=0xe0000000", run.call_args_list[1].args[0])
        self.assertIn(b"mov rax, [rip+actual+0]", run.call_args_list[3].kwargs["input"])
        for call in run.call_args_list:
            self.assertEqual(call.kwargs["timeout"], 3)
            self.assertEqual(call.kwargs["env"], {"BLACK_MAX_BLOCKS": "4096"})


class VectorTests(unittest.TestCase):
    def test_capture_all_outputs_before_clobbering_registers(self):
        reg = {"RSP": "1", "R13": "2", "RAX": "3", "RDX": "4", "XMM15": ["5", "6", "7", "8"],
               "XMM0": ["9", "10"], "MM2": "11"}
        values = vectors.fixture(fixture("mov rsp, 1", reg))
        source = vectors.probe(*values).decode()
        self.assertLess(source.index("mov [rip+saved_rsp], rsp"), source.index("mov rsp, 1"))
        self.assertLess(source.index("mov [rip+actual+0], rsp"), source.index("mov rsp, [rip+saved_rsp]"))
        self.assertLess(source.index("mov [rip+actual+24], rdx"), source.index("movabs rdx"))
        self.assertIn("vmovdqu [rip+actual+32], ymm15", source)
        self.assertIn("movdqu [rip+actual+64], xmm0", source)
        self.assertIn("movq [rip+actual+80], mm2", source)
        self.assertEqual(source.count("jne done"), 11)
        self.assertIn(b"mov rax, [rip+actual+56]", vectors.probe(*values, report=8))
        with self.assertRaises(ValueError):
            vectors.probe(*values, report=12)

    def test_physical_x87_slot_and_exponent_are_both_checked(self):
        reg = {"MM7": ["0x8000000000000000", "0x3fff"], "R8": "1", "RCX": "2"}
        source = vectors.probe(*vectors.fixture(fixture("fld1", reg))).decode()
        self.assertLess(source.index("mov [rip+actual+16], r8"), source.index("lea r8, [rip+state+32]"))
        self.assertIn("mov eax, 7\nsub eax, ecx\nand eax, 7\nshl eax, 4", source)
        self.assertIn("movzx edx, WORD PTR [r8+rax+8]\nmov [rip+actual+8], rdx", source)
        self.assertIn("movabs rdx, 0x3fff\ncmp QWORD PTR [rip+actual+8], rdx", source)
        self.assertEqual(source.count("jne done"), 4)

    def test_flags_memory_and_local_branches(self):
        program = """%macro cfmerge 0
        lahf
        mov [rel .flags + 1], ah
        %endmacro
        mov rdx, 0xe0000000
        lock bts qword [rdx + 8 * 0], 64 * 2 + 63
        cfmerge
        jnz .done
        repne movsb
        .done:
        mov rax, [rel .flags] ; PRIVATE"""
        code, data, output = vectors.fixture(fixture(program, {"RAX": "0x200"}, ".flags: dq 0"))
        self.assertEqual(output, {"RAX": [512]})
        self.assertEqual(code[1:4], ["lock bts qword PTR [rdx + 8 * 0], 191", "lahf", "mov [rip + input_0 + 1], ah"])
        self.assertEqual(code[4:7], ["jnz branch_6", "repne movsb", "branch_6:"])
        self.assertEqual(data, ["input_0:", ".quad 0x0"])
        self.assertNotIn(b"PRIVATE", vectors.probe(code, data, output))

    def test_reject_incomplete_or_unmodelled_inputs(self):
        for extra in ("ret", "jmp entry", "syscall", ".include external", "db 0xc3", "%include \"unknown\"",
                      "mov rax, [rel .missing]", "mov rax, [rip+saved_rsp]", "%rep 3", "mov rax, [rdx + foo]",
                      "%macro cfmerge 0\ncfmerge\n%endmacro\ncfmerge", "%macro cfmerge 0\nlahf"):
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                vectors.fixture(fixture("mov rax, 1\n" + extra, {"RAX": "1"}))
        for data in ("dq 0\nret", "dw 65536", "dd 1, external", ".a: db 0\n.a: db 0", "times 99999999 dq 0"):
            with self.subTest(data=data), self.assertRaises(ValueError):
                vectors.fixture(fixture("mov rax, 1", {"RAX": "1"}, data))
        for reg in ({}, {"RAX": "0", "rax": "0"}, {"RAX": str(1 << 64)}, {"XMM0": ["1"] * 3},
                    {"MM0": ["0", "65536"]}, {"RIP": "1"}, {"XMM16": ["0"] * 4}):
            with self.subTest(reg=reg), self.assertRaises(ValueError):
                vectors.fixture(fixture("mov rax, 1", reg))
        with self.assertRaisesRegex(ValueError, "duplicate key"):
            vectors.fixture(fixture("mov rax, 1", {"RAX": "1", "RBX": "1"}).replace(b"RBX", b"RAX"))

    @unittest.skipUnless(os.environ.get("BLACK_FEX_ROOT"), "set BLACK_FEX_ROOT for FEX 490bb02f")
    def test_reference_matrices_sweeps_and_diagnostics(self):
        directory = os.open(Path(os.environ["BLACK_FEX_ROOT"]) / "unittests/ASM", os.O_DIRECTORY)
        self.addCleanup(os.close, directory)
        suites = {key: tool.series_sources(directory, key) for key in vectors.SUITES}
        diagnostic = suites.pop("--differences")
        self.assertEqual(len(diagnostic), 90)
        self.assertIn("Primary/Primary_A4_REPNE.asm", diagnostic)
        self.assertIn("Atomics/adc_atomic64.asm", diagnostic)
        self.assertIn("Secondary/09_XX_01.asm", diagnostic)
        self.assertTrue(all(vectors.fixture(raw)[2] for raw in diagnostic.values()))
        cases = {name: (vectors.f64_fixture if option == "--x87-f64" else vectors.fixture)(raw)
                 for option, group in suites.items() for name, raw in group.items()}
        self.assertEqual(len(suites["--x87-f64"]), 131)
        self.assertEqual(len(cases), sum(map(len, suites.values())))
        sweeps = [code for name, (code, _, _) in cases.items() if name.startswith("VEX/full_")]
        self.assertEqual(len(sweeps), 9)
        self.assertEqual(sum(s.startswith("crc32 ") for code in sweeps for s in code), 6 * (7 * 256 + 2 * 16))
        for suffix in ("ps", "pd", "ss", "sd"):
            code, _, output = cases[f"VEX/vcmp{suffix}_full.asm"]
            count = 448 if suffix.startswith("p") else 224
            self.assertEqual(code.count("vptest ymm6, ymm6"), count)
            self.assertEqual(output, {"RCX": [count]})
        matrices = [code for name, (code, _, _) in cases.items() if name.startswith("X87/precision_test_")]
        self.assertEqual(len(matrices), 31)
        self.assertTrue(all(code.count("fldcw [rsp]") == 12 for code in matrices))
