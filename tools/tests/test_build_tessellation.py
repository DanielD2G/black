import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

TOOL = Path(__file__).resolve().parents[1] / "build-tessellation"
# Stands for CMake and Ninja: the archive is the source, and each build is counted.
CMAKE = """#!/bin/sh
if [ "$1" = --build ]; then
    [ -f "$2/libblack_tess.a" ] && [ ! native/tessellation/a.cpp -nt "$2/libblack_tess.a" ] && exit
    cp native/tessellation/a.cpp "$2/libblack_tess.a"
    echo build >> "$COUNT"
else
    touch target/tessellation/android/build.ninja
fi
"""


class CacheTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.base = Path(temporary.name)
        (self.base / "bin").mkdir()
        cmake = self.base / "bin/cmake"
        cmake.write_text(CMAKE)
        cmake.chmod(0o755)
        (self.base / "ndk").mkdir()
        (self.base / "ndk/source.properties").write_text("27")
        self.count = self.base / "count"

    def build(self, name, text, **env):
        root = self.base / name
        source = root / "native/tessellation/a.cpp"
        source.parent.mkdir(parents=True, exist_ok=True)
        (root / "tools").mkdir(exist_ok=True)
        shutil.copy(TOOL, root / "tools")
        if not source.exists() or source.read_text() != text:
            source.write_text(text)
        self.count.write_text("")
        env = dict(os.environ, PATH=f"{self.base / 'bin'}:{os.environ['PATH']}", COUNT=str(self.count),
                   ANDROID_NDK_HOME=str(self.base / "ndk"),
                   **{"BLACK_CACHE_DIR": str(self.base / "cache"), **env})
        subprocess.run([root / "tools/build-tessellation", "android"], cwd=root, env=env, check=True)
        self.assertEqual((root / "target/tessellation/android/libblack_tess.a").read_text(), text)
        return len(self.count.read_text().split())

    def test_builds_once_per_source(self):
        self.assertEqual(self.build("one", "a"), 1)
        self.assertEqual(self.build("one", "a"), 0)
        self.assertEqual(self.build("two", "a"), 0)

    def test_a_restored_archive_never_hides_a_change(self):
        self.build("one", "a")
        self.build("two", "a")
        os.utime(self.base / "two/target/tessellation/android/libblack_tess.a", (2**32, 2**32))
        self.assertEqual(self.build("two", "b"), 1)
        self.assertEqual(self.build("two", "a"), 0)

    def test_another_ndk_builds_again(self):
        self.build("one", "a")
        (self.base / "ndk/source.properties").write_text("28")
        self.assertEqual(self.build("two", "a"), 1)

    def test_can_be_turned_off(self):
        self.build("one", "a", BLACK_CACHE_DIR="")
        self.assertFalse((self.base / "cache").exists())
        self.assertEqual(self.build("two", "a", BLACK_CACHE_DIR=""), 1)


if __name__ == "__main__":
    unittest.main()
