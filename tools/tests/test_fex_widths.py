"""Compare templates with the pinned include as text, without passing NASM directives to an assembler."""

import hashlib
import os
from pathlib import Path
import re
import runpy
from types import SimpleNamespace
import unittest


tools = Path(__file__).resolve().parents[1]
lanes = SimpleNamespace(**runpy.run_path(str(tools / "check-fex-lanes")))
W = lanes.ADAPTERS["--widths"]


@unittest.skipUnless(os.environ.get("BLACK_FEX_ROOT"), "set BLACK_FEX_ROOT for FEX 490bb02f")
class Widths(unittest.TestCase):
    def setUp(self):
        self.root = Path(os.environ["BLACK_FEX_ROOT"]) / "unittests/ASM"
        fd = os.open(self.root, os.O_DIRECTORY)
        self.addCleanup(os.close, fd)
        self.pinned = lanes.series_sources(fd, "--widths") | lanes.series_sources(fd, "--widths-diff")

    def test_macros(self):
        source = (self.root / "Includes/modrm_oob_macros.mac").read_bytes()
        self.assertEqual(
            hashlib.sha256(source).hexdigest(), W.HELPERS["modrm_oob_macros.mac"]
        )
        clean = "\n".join(
            s
            for line in source.decode("ascii").splitlines()
            if (s := line.partition(";")[0].strip())
        )
        templates = {
            name: (int(n), body.splitlines())
            for name, n, body in re.findall(
                r"%macro ([a-z_2-5]+) ([2-5])\n(.*?)\n%endmacro", clean, re.S
            )
        }
        self.assertEqual(set(templates), set(W.FORMS) | {"rw3", "rw4"})
        for form, pattern in W.FORMS.items():
            count, body = templates[form]
            args = ["%" + str(i) for i in range(3, count + 1)]
            self.assertEqual(
                [
                    "%1 " + pattern.format(*args, m=addr)
                    for addr in ("[r15 - %2]", "[r14]")
                ],
                body,
            )
        self.assertEqual(templates["rw3"], (3, ["r3 %1, %2, %3", "w3 %1, %2, %3"]))

    def test_expansion_counts(self):
        sizes = [170, 62, 222, 288, 448, 38, 4, 206, 90, 60, 1272, 16, 177, 177, 50]
        actual = []
        for name, raw in self.pinned.items():
            code, data, output = W.fixture(raw)
            self.assertEqual(output, {"RAX": [1]})
            self.assertEqual(code[-1], "mov rax, 1")
            self.assertFalse(data)
            self.assertFalse(any("%" in x for x in code))
            self.assertEqual(
                sum(x.startswith(".byte ") for x in code),
                4 if name.endswith("/DDD.asm") else 0,
            )
            actual.append(len(code) - len(W.mapping()) - 4)
        self.assertEqual(actual, sizes)

    def test_rejected(self):
        good = self.pinned["modrm_oob/DDD.asm"]
        for bad in (
            good + b" ",
            good.replace(b"RAX", b"RDX"),
            good.replace(b'"1"', b'"0"'),
            good.replace(b"4096", b"8192"),
            good.replace(b"modrm_oob_macros", b"elsewhere"),
        ):
            with self.assertRaises(ValueError):
                W.fixture(bad)
        for line in (
            "x: .include foo",
            "r3 call, 8, rax",
            "r3 mov, 8, .quad",
            "w2 mov, 600",
            "w3 nop, 8, xmm0",
            "r4 .incbin, 4, eax, 1",
            "%include foo",
            "w3_size inc, 2, 1",
            "r3 mov, 8, xmm0 ; nop",
            "r4_fma vaddps, 16, xmm0",
        ):
            with self.assertRaises(ValueError):
                W.pair(line)


if __name__ == "__main__":
    unittest.main()
