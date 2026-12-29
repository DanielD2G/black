import contextlib
import io
from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
suite = runpy.run_path(str(Path(__file__).resolve().parents[1] / "check-android-lanes"))


class AndroidLaneTests(unittest.TestCase):
    def setUp(self):
        self.cases = [("synthetic.asm", (None, None, {"XMM0": [1, 2]}))]
        self.capture = self.enterContext(contextlib.redirect_stdout(io.StringIO()))

    def check(self, data):
        return suite["check_results"](data, self.cases)

    def test_success_requires_return_and_exit(self):
        data = b"BLACK-CASE probes/000.exe\r\nreturned 0x0\r\nBLACK-STATUS 0\r\n"
        self.assertTrue(self.check(data))
        self.assertIn("passed=1 qwords=2", self.capture.getvalue())
        self.assertFalse(self.check(data.replace(b"0x0", b"0x1")))
        self.assertFalse(self.check(data.replace(b"STATUS 0", b"STATUS 1")))
        self.assertFalse(self.check(data.replace(b"returned 0x0", b"")))

    def test_disordered_duplicate_or_partial_batch_is_rejected(self):
        data = b"BLACK-CASE probes/000.exe\nreturned 0x0\nBLACK-STATUS 0\n"
        for bad in [b"", data + data, data[:-4], data.replace(b"000", b"001"), b"unexpected\n" + data]:
            with self.subTest(output=bad), self.assertRaises(ValueError):
                self.check(bad)
