import fcntl
import importlib.machinery
import importlib.util
import os
from pathlib import Path
import platform
import subprocess
import tempfile
import unittest
from unittest import mock

TOOL = Path(__file__).resolve().parents[1] / "android-fast"
loader = importlib.machinery.SourceFileLoader("android_fast", str(TOOL))
fast = importlib.util.module_from_spec(importlib.util.spec_from_loader("android_fast", loader))
loader.exec_module(fast)


@unittest.skipUnless(platform.system() == "Darwin", "clones need APFS")
class SeedTest(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        base = Path(temporary.name).resolve()
        self.old, self.new = base / "old", base / "new"
        git = ["git", "-c", "user.name=t", "-c", "user.email=t@example.com", "-C", self.old]
        subprocess.run(["git", "init", "-q", self.old], check=True)
        subprocess.run([*git, "commit", "-q", "--allow-empty", "-m", "x"], check=True)
        subprocess.run([*git, "worktree", "add", "-q", "--detach", self.new], check=True)
        self.lab = self.old / "target/lab"
        for part in fast.PARTS:
            for name in (".fingerprint/libc-1", ".fingerprint/black-1", "incremental/black-1", "deps"):
                (self.lab / part / name).mkdir(parents=True)
                (self.lab / part / name / "file").write_text(name)
            (self.lab / part / ".cargo-lock").touch()
        for name in ("black", "black-stripped"):
            (self.lab / fast.PARTS[0] / name).write_text("binary")
        patch = mock.patch.object(fast, "ROOT", self.new)
        patch.start()
        self.addCleanup(patch.stop)

    def files(self):
        lab = self.new / "target/lab"
        return {str(p.relative_to(lab)) for p in lab.rglob("*") if p.is_file()}

    def test_takes_dependencies_but_nothing_of_black(self):
        fast.seed()
        self.assertEqual(self.files(), {f"{part}/{name}" for part in fast.PARTS for name in
                                        (".cargo-lock", ".fingerprint/libc-1/file", "deps/file")})
        self.assertTrue((self.lab / fast.PARTS[0] / "black").is_file())
        self.assertTrue((self.lab / fast.PARTS[0] / ".fingerprint/black-1/file").is_file())

    def test_skips_a_donor_that_is_building(self):
        with (self.lab / fast.PARTS[1] / ".cargo-lock").open("r+") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            fast.seed()
        self.assertEqual(self.files(), set())

    def test_leaves_an_existing_build_alone(self):
        own = self.new / "target/lab" / fast.PARTS[0] / "deps/own"
        own.parent.mkdir(parents=True)
        own.touch()
        fast.seed()
        self.assertEqual(self.files(), {f"{fast.PARTS[0]}/deps/own"})

    def test_can_be_turned_off(self):
        with mock.patch.dict(os.environ, BLACK_BUILD_SEED="0"):
            fast.seed()
        self.assertEqual(self.files(), set())


if __name__ == "__main__":
    unittest.main()
