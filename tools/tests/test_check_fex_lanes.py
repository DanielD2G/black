import contextlib
import hashlib
import importlib.machinery
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock


loader = importlib.machinery.SourceFileLoader("lanes", str(Path(__file__).resolve().parents[1] / "check-fex-lanes"))
tool = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(tool)


def sample():
    rows = [[1, 2, 3, 4], [9, 11, 13, 15], [71, 72, 73, 74], [32, 24, 16, 8]]
    expected = [[8, 9, 3, 4], [103, 80, 0, 0], rows[2], rows[3]]
    reg = {f"XMM{i}": list(map(hex, words)) for i, words in enumerate(expected)}
    header = json.dumps({"HostFeatures": ["AVX"], "RegData": reg})
    lines = ["%ifdef CONFIG", header, "%endif", "vmovaps ymm0, [rel .data]"]
    lines += [f"vmovaps ymm{i}, [rel .data + ({i} * 32)]" for i in range(1, 4)]
    lines += ["xorps xmm0, xmm1", "vxorps xmm1, xmm2, xmm3", "hlt", "align 32", ".data:"]
    lines += ["dq " + ", ".join(map(hex, words)) for words in rows]
    return "\n".join(lines)


def result(out=b"returned 0x0\n", status=0):
    return subprocess.CompletedProcess([], status, out, b"")


class LaneTests(unittest.TestCase):
    def test_arithmetic_requires_reviewed_sources_and_preserves_stack(self):
        self.assertEqual(len(tool.ARITHMETIC), 15)
        source = b'%ifdef CONFIG\n{"RegData":{"RAX":"7","RSP":"1"}}\n%endif\nmov esp, 1\nbzhi rax, rax, rsp\nhlt\n'
        with mock.patch.object(tool, "read_regular", return_value=source):
            with self.assertRaisesRegex(ValueError, "unknown arithmetic"):
                tool.arithmetic(1, "bzhi.asm")
            with mock.patch.dict(tool.ARITHMETIC, {"bzhi.asm": hashlib.sha256(source).hexdigest()}):
                code, data, output = tool.arithmetic(1, "bzhi.asm")
        self.assertEqual(code, ["mov r10d, 1", "bzhi rax, rax, r10"])
        self.assertEqual(output, {"RAX": [7], "R10": [1]})
        asm = tool.probe(code, data, output)
        self.assertLess(asm.index(b"cmp rax, r13"), asm.index(b"mov eax, 1"))
        self.assertIn(b"cmp r10, r13", asm)
        with self.assertRaises(ValueError):
            tool.probe([], [], {"R13": [7]})
        with self.assertRaises(ValueError):
            tool.probe([], [], {"RDX": [5], "RAX": [7]})

    def test_arithmetic_does_not_consume_unlisted_assembly(self):
        with mock.patch.object(tool, "read_regular") as read:
            with self.assertRaises(ValueError):
                tool.arithmetic(1, "../bextr.asm")
            read.assert_not_called()

    def test_permutation_checksums_keep_their_input_table(self):
        asm = tool.probe(["mov rax, [rip + inputs]"], [[42]], {"RAX": [42]})
        self.assertIn(b"inputs:\n.quad 0x2a", asm)
        self.assertIn(b"mov r8, rax", asm)

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.cases = self.root / "unittests/ASM/SSELanePreservation"
        self.cases.mkdir(parents=True)
        self.fixture = self.cases / "xorps.asm"
        self.fixture.write_text(sample())
        self.stdout = self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.enterContext(contextlib.redirect_stderr(io.StringIO()))
        self.enterContext(mock.patch.object(tool.shutil, "which", return_value="/bin/echo"))
        self.run = self.enterContext(mock.patch.object(tool.subprocess, "run", return_value=result()))

    def batch(self, *extra):
        return tool.main(["--fex", str(self.root), "--black", "/bin/echo", *extra])

    def test_fixed_templates_and_bounded_child_processes(self):
        self.fixture.write_text(sample() + " ; PRIVATE_SENTINEL")
        self.assertEqual(self.batch("--strict"), 0)
        assemble, link, execute = self.run.call_args_list
        source = assemble.kwargs["input"]
        self.assertNotIn(b"PRIVATE_SENTINEL", source)
        self.assertNotIn(b"hlt", source)
        self.assertIn(b"vxorps xmm1, xmm2, xmm3", source)
        self.assertEqual(source.count(b"cmp QWORD PTR"), 16)
        self.assertEqual(source.count(b"vmovdqu [rsp]"), 4)
        for call in (assemble, link, execute):
            self.assertFalse(call.kwargs.get("shell"))
            self.assertEqual(call.kwargs["timeout"], 3)
            self.assertEqual(call.kwargs["env"], {"BLACK_MAX_BLOCKS": "256"})
            self.assertNotIn(str(self.root), str(call.args))
        self.assertFalse(Path(execute.kwargs["cwd"]).exists())

    def test_gather_requires_reviewed_source_set_and_fixed_operands(self):
        vex = self.cases.parent / "VEX"
        vex.mkdir()
        with self.assertRaises(SystemExit):
            self.batch("--gathers")
        config = json.dumps({"RegData": {"XMM4": ["0"] * 4}})
        raw = (f"%ifdef CONFIG\n{config}\n%endif\n; private marker\n"
               "mov [rel .index_overflow + 3 * 8], rbx\n"
               "lea rax, [rel .inputs]\nvmovaps ymm0, [rel .index_overflow]\n"
               "vpgatherdd ymm4, [ymm0 * 4 + rax + 8], ymm1\nhlt\n.inputs:\ndq 1, 2, 3, 4\n").encode()
        files = {f"vpgather_dd_{i:02d}.asm": raw for i in range(96)}
        for name, data in files.items():
            (vex / name).write_bytes(data)
        with self.assertRaises(SystemExit):
            self.batch("--gathers", "--strict")
        self.run.assert_not_called()
        with mock.patch.object(tool, "gather_sources", return_value={"case.asm": raw}):
            self.assertEqual(self.batch("--gathers", "--strict"), 0)
        asm = self.run.call_args_list[0].kwargs["input"]
        self.assertIn(b"mov [rsp+24], rbx", asm)
        self.assertIn(b"vmovups ymm0, [rsp]", asm)
        self.assertIn(b"vpgatherdd ymm4, [rax+ymm0*4+8], ymm1", asm)
        self.assertNotIn(b"private marker", asm)
        for bad in (raw.replace(b"ymm0 * 4", b"ymm0 * 3"), raw.replace(b"3 * 8", b"4 * 8"),
                    raw.replace(b"hlt", b"add rsp, 40\nhlt")):
            with self.assertRaises(ValueError):
                tool.gather(bad)

    def test_permutation_suite_rejects_unreviewed_bytes_before_assembly(self):
        vex = self.cases.parent / "VEX"
        vex.mkdir()
        fixture = vex / "vpermilps_imm.asm"
        output = {f"XMM{n}": ["0"] * 4 for n in range(1, 7)}
        config = json.dumps({"HostFeatures": ["AVX"], "RegData": output})
        raw = f"%ifdef CONFIG\n{config}\n%endif\n; private marker\ndq 0, 0, 0, 0\n".encode()
        with mock.patch.object(tool, "PERMUTATIONS", {fixture.name: hashlib.sha256(raw).hexdigest()}):
            fixture.write_bytes(raw + b"jmp somewhere\n")
            self.assertEqual(self.batch("--permutations"), 1)
            self.run.assert_not_called()
            fixture.write_bytes(raw)
            self.assertEqual(self.batch("--permutations", "--strict"), 0)
            asm = self.run.call_args_list[0].kwargs["input"]
            self.assertNotIn(b"private marker", asm)
            self.assertIn(b"vpermilps ymm6, ymm0, 170", asm)
            self.assertEqual(asm.count(b"cmp QWORD PTR"), 24)
            self.run.reset_mock()
            fixture.unlink()
            fixture.symlink_to(self.fixture)
            self.assertEqual(self.batch("--permutations"), 1)
            self.run.assert_not_called()

    def test_crc_sweeps_preserve_checksum_width_and_wrap_input_offsets(self):
        reg = {"RAX": "0x4242", "RBX": "0x5353"}
        raw = "db " + ", ".join(["0x42"] * 8192)
        code, data, output = tool.permutation_sweep("full_vpermilpd_imm", raw, reg)
        self.assertEqual(len(data), 256)
        self.assertEqual(output, {"RAX": [0x4242], "RBX": [0x5353]})
        self.assertEqual(sum(s.startswith("crc32 ") for s in code), 16*6)
        self.assertIn("vpermilpd xmm0, [rip + inputs + 240], 15", code)
        code, _, _ = tool.permutation_sweep("full_vpermq_imm", raw, {"RAX": "0x1"})
        self.assertIn("vpermq ymm0, [rip + inputs + 0], 128", code)
        self.assertIn("vpermq ymm0, [rip + inputs + 4064], 255", code)
        self.assertEqual(sum(s.startswith("crc32 ") for s in code), 256*4)
        with self.assertRaises(ValueError):
            tool.permutation_sweep("full_vperm2x128", raw, reg)

    def test_malformed_cases_never_reach_assembler(self):
        for before, after in (
            ("XMM0", "XMM1"),
            ("0x8", "0x10000000000000000"),
            ("0x8", "1+1"),
            ("[rel .data]", "[rax]"),
            ("xorps xmm0", "jmp xmm0"),
            ("xorps xmm0", "%include 'file'\nxorps xmm0"),
            ("hlt", "ret\nhlt"),
            ("align 32", ".incbin 'file'"),
            ("dq 0x1,", "dq 0x1\n.byte 0xcc,"),
            ("vxorps xmm1, xmm2, xmm3", "vxorps xmm1, xmm2, xmm7"),
        ):
            with self.subTest(after=after):
                self.fixture.write_text(sample().replace(before, after, 1))
                self.assertEqual(self.batch(), 1)
        self.run.assert_not_called()

    def test_baseline_checks_only_unsupported_cases_and_reuses_the_same_pe(self):
        unsupported = result(b"stopped: unsupported: vxorps\n", 1)
        for control, status in [(result(), "regression"), (unsupported, "unsupported"),
                                (result(b"bad", 1), "error")]:
            with self.subTest(status=status):
                self.run.reset_mock()
                self.run.side_effect = [result(), result(), unsupported, control]
                self.assertEqual(self.batch("--baseline", "/usr/bin/true"), 1)
                self.assertIn(f"{status} 'xorps.asm'", self.stdout.getvalue())
                self.assertEqual(self.run.call_count, 4)
                self.assertEqual(self.run.call_args_list[2].kwargs, self.run.call_args_list[3].kwargs)
        self.run.reset_mock()
        self.run.side_effect = [result(), result(), result()]
        self.assertEqual(self.batch("--baseline", "/usr/bin/true"), 0)
        self.assertEqual(self.run.call_count, 3)

    def test_immediate_and_memory_forms(self):
        text = sample().replace("xorps", "blendps").replace("xmm0, xmm1", "xmm0, xmm1, 0b101")
        text = text.replace("xmm2, xmm3", "xmm2, xmm3, 255")
        code, _, _ = tool.vector("blendps", text)
        self.assertEqual(code[-2:], ["blendps xmm0, xmm1, 5", "vblendps xmm1, xmm2, xmm3, 255"])
        with self.assertRaises(ValueError):
            tool.vector("blendps", text.replace("255", "256"))
        self.assertEqual(tool.instruction("movups xmm0, [rel .data]", "movups", "xmm0, [rel .data]"),
                         "movups xmm0, [rip + inputs]")

    def test_rejects_redirects_special_files_and_invalid_paths(self):
        self.fixture.write_bytes(b"X" * (tool.LIMIT + 1))
        (self.cases / "load.asm").symlink_to(self.fixture)
        (self.cases / "not valid.asm").write_text(sample())
        os.mkfifo(self.cases / "fifo.asm")
        self.assertEqual(self.batch(), 1)
        self.assertIn("rejected=4", self.stdout.getvalue())
        with self.assertRaises(SystemExit):
            self.batch(str(self.fixture))
        self.run.assert_not_called()

    def test_mismatch_identifies_first_bad_upper_lane(self):
        self.run.side_effect = [result(), result(), result(b"returned 0x7\n")]
        self.assertEqual(self.batch(), 1)
        self.assertIn("YMM1[2] expected 0x0000000000000000", self.stdout.getvalue())

    def test_batch_separates_missing_forms_from_black_rejections(self):
        (self.cases / "blendps.asm").write_text(
            sample().replace("xorps", "blendps").replace("xmm0, xmm1", "xmm0, xmm1, 1")
            .replace("xmm2, xmm3", "xmm2, xmm3, 0"))
        (self.cases / "unknown.asm").write_text(sample())
        self.run.side_effect = [result(), result(), result(b"stopped: unsupported: vblendps xmm1\n", 1),
                                result(), result(), result()] * 3
        self.assertEqual(self.batch(), 0)
        self.assertIn("passed=1 mismatch=0 unsupported=1 skipped=1 rejected=0 error=0", self.stdout.getvalue())
        self.assertEqual(self.batch("--strict"), 1)
        self.assertEqual(self.batch("--min-passed", "2"), 1)

    def test_empty_or_skipped_only_batch_never_succeeds(self):
        self.fixture.write_text(sample().replace('["AVX"]', '["AVX","SHA"]'))
        self.assertEqual(self.batch(), 1)
        self.fixture.unlink()
        with self.assertRaises(SystemExit):
            self.batch()
        self.run.assert_not_called()

    def test_crashes_timeouts_and_unexpected_output_fail(self):
        for outcome in (result(b"", -9), result(b"", 0), result(b"returned 0xFF\n"),
                        result(b"returned 0x123\n"), subprocess.TimeoutExpired(["black"], 3)):
            self.run.side_effect = [result(), result(), outcome]
            self.assertEqual(self.batch(), 1)
            self.assertFalse(Path(self.run.call_args.kwargs["cwd"]).exists())

def extended_sample(registers, forms, features=("AVX",), rows=2):
    header = json.dumps({"HostFeatures": features, "RegData": registers})
    return "\n".join(["%ifdef CONFIG", header, "%endif", *forms, "hlt", "align 32", ".data:",
                      *(["dq 0x5, 0x6, 0x7, 0x8"] * rows)])


class AdditionalForms(unittest.TestCase):
    def test_nonconsecutive_vector_indices_are_not_renumbered(self):
        reg = {"XMM0": ["0"] * 4, "XMM2": ["0x9"] * 4}
        source = extended_sample(reg, [
            "vmovapd ymm0, [rel .data]", "vmovapd ymm2, [rel .data]",
            "pclmulqdq xmm0, [rel .data + 32], 17", "vpclmulqdq xmm2, xmm2, [rel .data + 32], 17",
        ], ["AVX", "PCLMUL"])
        values = tool.vector("pclmulqdq", source)
        self.assertIn(b"vmovdqu [rsp], ymm2", tool.probe(*values))
        with mock.patch.object(tool.subprocess, "run", side_effect=[result(), result(), result(b"returned 0x5\n")]):
            status, msg = tool.execute("black", "as", "ld", *values)
            self.assertEqual(status, "mismatch")
            self.assertIn("YMM2[0]", msg)
        for text in (source.replace("XMM2", "XMM1"), source.replace("17", "256"),
                     source.replace("[rel .data + 32]", "[rax]"), source.replace("17", "17 ;\nret")):
            with self.assertRaises(ValueError):
                tool.vector("pclmulqdq", text)

    def test_integer_inputs_and_expected_registers_are_independent(self):
        reg = {"RAX": "7", "RBX": "13", **{f"XMM{i}": ["0"] * 4 for i in range(3)}}
        source = extended_sample(reg, [
            "mov rax, 7", "mov rbx, 14", "vmovaps ymm0, [rel .data]",
            "vmovaps ymm1, [rel .data + (1 * 32)]", "vmovaps ymm2, [rel .data + (2 * 32)]",
            "cvtsi2sd xmm0, rax", "vcvtsi2sd xmm1, xmm2, rbx",
        ], rows=3)
        values = tool.vector("cvtsi2sd", source)
        asm = tool.probe(*values)
        self.assertLess(asm.index(b"mov r8, rax"), asm.index(b"mov eax, 1"))
        self.assertIn(b"cmp rbx, rdx", asm)
        self.assertIn(b"movabs rdx, 0xd", asm)
        with mock.patch.object(tool.subprocess, "run", side_effect=[result(), result(), result(b"returned 0x2\n")]):
            status, msg = tool.execute("black", "as", "ld", *values)
            self.assertEqual(status, "mismatch")
            self.assertIn("RBX", msg)
        with self.assertRaises(ValueError):
            tool.vector("cvtsi2sd", source.replace('"13"', '"18446744073709551616"'))

    def test_comparison_macro_uses_fixed_helper_and_width(self):
        reg = {f"XMM{i}": ["0"] * 4 for i in range(16)}
        source = extended_sample(reg, [
            '%include "sse_scalar_compare_utils.mac"', "load_all_initial_data", "perform_compare_tests cmpss, 0",
        ], rows=8)
        source += "\nalign 32\n.scalar_data:\n" + "dd 0x42\n" * 8
        code, data, output = tool.vector("cmpss", source)
        self.assertEqual((len(code), len(output), len(data[-1])), (32, 16, 4))
        self.assertIn("xmm15, xmm15, [rip + inputs + 284], 7", code[-1])
        self.assertNotIn(b"%include", tool.probe(code, data, output))
        with self.assertRaises(ValueError):
            tool.vector("cmpss", source.replace("sse_scalar_compare_utils.mac", "other.mac"))
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            (root / "Includes").mkdir()
            (root / "Includes/sse_scalar_compare_utils.mac").write_text("untrusted")
            (root / "SSELanePreservation").mkdir()
            (root / "SSELanePreservation/cmpss.asm").write_text(source)
            fd = os.open(root / "SSELanePreservation", os.O_DIRECTORY)
            try:
                with self.assertRaisesRegex(ValueError, "unknown helper"):
                    tool.read_case(fd, "cmpss.asm")
            finally:
                os.close(fd)

    def test_selection_rejects_changed_macro_and_oversized_fields(self):
        data = ["dq 0, 0, 0, 0"] * 4
        data += ["%macro d 2", "dq (%1 | (%2 << 8)), 0", "%endmacro", "align 32", ".selection:"]
        words = tool.selection("extrq_variable", data + ["d 9, 27"] * 8)[-1]
        self.assertEqual(words, [9 | (27 << 8), 0] * 8)
        for bad in ("d 1, 64", "d 0, 8 | 1", "d 1, 1, 3", "%include x"):
            with self.assertRaises(ValueError):
                tool.selection("extrq_variable", data + [bad] * 8)
        data[5] = "dq %2, %1"
        with self.assertRaises(ValueError):
            tool.selection("extrq_variable", data + ["d 9, 27"] * 8)
