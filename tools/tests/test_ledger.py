import subprocess
import tempfile
import unittest
from pathlib import Path

SOURCE = Path(__file__).with_name("ledger.c")


class Ledger(unittest.TestCase):
    def test_native(self):
        with tempfile.TemporaryDirectory() as out:
            program = Path(out) / "ledger"
            subprocess.run(["cc", "-std=gnu11", "-O2", "-Wall", "-Wextra", "-Werror", SOURCE, "-o", program], check=True)
            objects = subprocess.run([program], capture_output=True, text=True)
            lines = subprocess.run([program, "lines"], capture_output=True, text=True)
        self.assertEqual((objects.returncode, objects.stdout), (0, ""))
        self.assertEqual((lines.returncode, lines.stdout), (0, ""))
        # The first allocation, two moves of the driver by 64 MB, and the release.
        told = [line.split(" held_mb=")[1].split()[0] for line in lines.stderr.splitlines()]
        self.assertEqual(told, ["0", "64", "128", "160"])
