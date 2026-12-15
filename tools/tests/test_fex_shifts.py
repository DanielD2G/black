import importlib.machinery
import importlib.util
import json
import os
from pathlib import Path
import tempfile
import unittest


loader = importlib.machinery.SourceFileLoader("shifts", str(Path(__file__).resolve().parents[1] / "check-fex-lanes"))
tool = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(tool)


def fixture(body, **reg):
    header = json.dumps({"RegData": reg})
    return f"%ifdef CONFIG\n{header}\n%endif\n{body}\nhlt\n".encode("ascii")


class ShiftTests(unittest.TestCase):
    def test_only_the_reviewed_set_can_be_assembled(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        paths = []
        for group, names in tool.SHIFT_FILES.items():
            (root / group).mkdir()
            prefix = "0F_" if group == "TwoByte" else ""
            for stem in names.split():
                path = root / group / f"{prefix}{stem}.asm"
                path.write_bytes(fixture("shld ax, dx, 16", RAX="1"))
                paths.append(path)
        self.assertEqual(len(paths), 20)
        directory = os.open(root, os.O_DIRECTORY)
        self.addCleanup(os.close, directory)
        with self.assertRaisesRegex(ValueError, "unknown shift fixtures"):
            tool.shift_sources(directory)
        paths[0].unlink()
        paths[0].symlink_to(paths[1])
        with self.assertRaises(OSError):
            tool.shift_sources(directory)

    def test_remaps_scratch_and_preserves_all_results(self):
        body = ("mov rdx, 0xe0000000\nmov [rdx + 8 * 7], rax\n"
                "shrd qword [rdx + 8 * 7 + 0], rax, cl\nmov rsi, qword [rdx + 8 * 7]")
        asm = tool.probe(*tool.shift("TwoByte/0F_AD.asm", fixture(body, RSI="0xFA")))
        self.assertIn(b"shrd qword PTR [rsp + 56], rax, cl", asm)
        self.assertIn(b"mov rsi, [rsp + 56]\nadd rsp, 64", asm)
        self.assertNotIn(b"0xe0000000", asm)
        for invalid in (body.replace("7 + 0", "7 + 4"), body.replace("7]", "8]"),
                        body.replace("qword [rdx", "word [rdx"), body + "\ncmovo rsp, r11"):
            with self.assertRaises(ValueError):
                tool.shift("TwoByte/0F_AD.asm", fixture(invalid, RSI="0"))

    def test_register_results_survive_stack_and_checker_scratch(self):
        raw = fixture("mov rsp, 0\nshld r14w, r15w, cl\ncmovo rsp, r11", r10="1", RSP="0")
        asm = tool.probe(*tool.shift("TwoByte/0F_A5_4.asm", raw))
        self.assertIn(b"movq xmm0, rsp\nmov rsp, 0", asm)
        self.assertIn(b"mov rdi, rsp\nmovq rsp, xmm0", asm)
        self.assertIn(b"cmp rdi, r13", asm)
        raw = fixture("shrd ax, dx, cl\nsetc cl\nmov r13, rcx", RAX="1", R13="1")
        asm = tool.probe(*tool.shift("FEX_bugs/SHLD_CF.asm", raw))
        self.assertLess(asm.index(b"mov r10, r13"), asm.index(b"movabs r13"))
        self.assertIn(b"cmp r10, r13", asm)

    def test_rejects_unknown_operations_and_duplicate_registers(self):
        body = "shrd edi, ebp, 1"
        for extra in ("ret", ".include x", "mov rsp, 0", "mov rbx, [rsp]", "shrd edi, ebp, 256"):
            with self.assertRaises(ValueError):
                tool.shift("FEX_bugs/SHRD_OF.asm", fixture(body + "\n" + extra, RAX="1"))
        with self.assertRaises(ValueError):
            tool.shift("FEX_bugs/SHRD_OF.asm", fixture(body, RAX="1", rax="0"))
        with self.assertRaises(ValueError):
            tool.shift("../unexpected.asm", fixture(body, RAX="1"))
