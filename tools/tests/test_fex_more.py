import json
from pathlib import Path
import runpy
from types import SimpleNamespace
import unittest


tools = Path(__file__).resolve().parents[1]
lanes = SimpleNamespace(**runpy.run_path(str(tools / "check-fex-lanes")))
more = lanes.ADAPTERS["--more"]


def source(program, data="", **config):
    config.setdefault("RegData", {"RAX": "1"})
    return f"%ifdef CONFIG\n{json.dumps(config)}\n%endif\n{program}\nhlt\n{data}".encode()


class MoreTests(unittest.TestCase):
    def test_cpuid_and_both_exits_reach_full_register_capture(self):
        raw = source("cpuid\njz take\nmov eax, 5\nhlt\ntake:\nmov eax, 1",
                     Match="All", RegData={"RAX": "1", "RSP": "0", "XMM2": ["1", "2"]})
        code, data, output = more.fixture(raw)
        self.assertEqual(code, ["cpuid", "jz branch_4", "mov eax, 5", "jmp more_capture",
                                "branch_4:", "mov eax, 1", "more_capture:"])
        self.assertEqual(output, {"RAX": [1], "RSP": [0], "XMM2": [1, 2]})
        asm = lanes.vectors.probe(code, data, output)
        self.assertLess(asm.index(b"mov [rip+actual+8], rsp"), asm.index(b"mov rsp, [rip+saved_rsp]"))
        self.assertEqual(asm.count(b"jne done"), 4)

    def test_indirect_jump_and_invalid_encoding_stay_inside_program(self):
        raw = source("lea rdi, [rel .here]\nmov [rsi - 8], rdi\njmp [rsi - 8]\ndb 0xf, 0x3b\n.here:\nmov eax, 1")
        self.assertEqual(more.fixture(raw)[0], ["lea rdi, [rip + branch_4]", "mov [rsi - 8], rdi",
                         "jmp QWORD PTR [rsi - 8]", ".byte 0x0f, 0x3b", "branch_4:", "mov eax, 1", "more_capture:"])

    def test_writable_code_is_limited_to_guest_patch_body(self):
        program = "jmp start\npatched_op:\nmov rax,-1\nret\nstart:\nmov byte [rel patched_op], 0xc3\ncall patched_op"
        code, data, output = more.fixture(source(program))
        self.assertEqual(code[:3], ["jmp more_smc", '.section .smc,"xw"', "more_smc:"])
        self.assertIn("mov byte PTR [rip + branch_1], 195", code)
        self.assertEqual(code[-3:], ["jmp more_capture", ".text", "more_capture:"])
        asm = lanes.vectors.probe(code, data, output)
        self.assertLess(asm.rindex(b".text"), asm.index(b"mov [rip+actual+0], rax"))
        for bad in ("mov byte [rel patched_op + 1], 0xc3", "mov byte [rel patched_op], 0x90",
                    "mov dword [rel patched_op], 0xc3"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                more.fixture(source(program.replace("mov byte [rel patched_op], 0xc3", bad)))

    def test_reciprocal_checks_use_fixture_inputs_independent_of_regdata(self):
        program = ('%include "checkprecision.mac"\nsection .text\nglobal _start\n_start:\n'
                   'check_relerr rel eresult1, rel result1, rel tolerance')
        values = "section .data\nresult1 dd 0\neresult1: dd 1.5\ntolerance: dd 0.1\ndefine_check_data_constants"
        first = more.fixture(source(program, values))
        second = more.fixture(source(program, values, RegData={"RAX": "0"}))
        self.assertEqual(first[:2], second[:2])
        self.assertIn("comiss xmm12, xmm13", first[0])
        self.assertIn("setnc al", first[0])
        self.assertIn(".long 0x7fffffff", first[1])

    def test_rejects_unchecked_directives_registers_and_branches(self):
        for program in ("syscall", "db 0x0f, 0x05", "jmp [rsi - 4]", "jz nowhere", "hlt",
                        ".section .other", "a:\na:\nmov eax, 1", '%include "bogus.mac"'):
            with self.subTest(program=program), self.assertRaises(ValueError):
                more.fixture(source(program))
        for profile in ({"RegData": {}}, {"RegData": {"XMM1": ["1"]}}, {"Match": "None"}, {"Mode": "32BIT"}):
            with self.subTest(profile=profile), self.assertRaises(ValueError):
                more.fixture(source("mov eax, 1", **profile))
