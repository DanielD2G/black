import contextlib
import io
from pathlib import Path
import runpy
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

runtime = runpy.run_path(str(Path(__file__).resolve().parents[1] / "check-android-runtime"))
HEADER = "  Class: ELF64\n  Machine: AArch64\n"
DEPENDENCY = "0x0001 (NEEDED) Shared library: [{}]\n"


class RuntimeTests(unittest.TestCase):
    def test_only_approved_android_dependencies(self):
        inspect = runtime["inspect"]
        for machine, library, ok in (("AArch64", "libc.so", True), ("AArch64", "libwine.so", False),
                                     ("X86-64", "libc.so", False), ("ARM", "libc.so", False)):
            table = HEADER.replace("AArch64", machine) + DEPENDENCY.format(library)
            with self.subTest(machine=machine, library=library), patch(
                    "subprocess.check_output", return_value=table), contextlib.redirect_stdout(io.StringIO()):
                args = ("readelf", Path("test"), runtime["ANDROID"])
                if ok:
                    inspect(*args)
                else:
                    with self.assertRaises(ValueError):
                        inspect(*args)

    def test_inventory_allows_guest_pe_and_rejects_other_abis(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "Black.apk"
            with ZipFile(path, "w") as apk:
                for name in runtime["LOCAL"]:
                    apk.writestr(f"lib/arm64-v8a/{name}", b"test")
                apk.writestr("assets/triangle.exe", b"MZ")
            with patch("subprocess.check_output", return_value=HEADER + DEPENDENCY.format("libc.so")) as run:
                with contextlib.redirect_stdout(io.StringIO()):
                    runtime["check"]("readelf", path, None)
                self.assertEqual(run.call_count, 3)
                with ZipFile(path, "a") as apk:
                    apk.writestr("lib/x86_64/libblack.so", b"test")
                with self.assertRaisesRegex(ValueError, "inventory"):
                    runtime["check"]("readelf", path, None)
                self.assertEqual(run.call_count, 3)
