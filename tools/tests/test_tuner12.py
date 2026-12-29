import subprocess
import tempfile
import unittest
from pathlib import Path

SOURCE = Path(__file__).with_name("tuner12.c")


class Tuner12(unittest.TestCase):
    def test_native(self):
        with tempfile.TemporaryDirectory() as out:
            program = Path(out) / "tuner12"
            subprocess.run(["cc", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", "-Wno-unused-function", SOURCE,
                            "-o", program], check=True)
            run = subprocess.run([program], capture_output=True, text=True)
        self.assertEqual((run.returncode, run.stdout), (0, ""))
