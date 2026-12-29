import os
import subprocess
import tempfile
import unittest
from pathlib import Path

SOURCE = Path(__file__).with_name("driver12.c")
SDK = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
NDK = Path(os.environ.get("ANDROID_NDK_HOME", SDK / "ndk/27.3.13750724"))
HEADERS = Path(os.environ.get("BLACK_VULKAN_HEADERS",
                              NDK / "toolchains/llvm/prebuilt/darwin-x86_64/sysroot/usr/include"))


@unittest.skipUnless((HEADERS / "vulkan/vulkan.h").exists(), "no Vulkan headers")
class DriverTest(unittest.TestCase):
    def check(self, *flags, args=()):
        with tempfile.TemporaryDirectory() as folder:
            program = Path(folder, "driver12")
            subprocess.run(["clang", "-std=gnu11", "-O2", "-g", "-Wall", "-Wextra", "-Werror", *flags,
                            "-idirafter", HEADERS, "-o", program, SOURCE], check=True)
            run = subprocess.run([program, *args], capture_output=True, text=True, timeout=120)
            self.assertEqual((run.returncode, run.stdout), (0, "driver ok\n"), run.stderr[-4000:])

    def test_the_driver_gets_every_call_in_order(self):
        self.check()

    def test_threads(self):
        self.check("-fsanitize=thread", "-D__SANITIZE_THREAD__=1", args=("short",))

    def test_memory(self):
        self.check("-fsanitize=address,undefined", "-fno-sanitize-recover=undefined", args=("short",))


if __name__ == "__main__":
    unittest.main()
