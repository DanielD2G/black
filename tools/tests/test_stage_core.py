import contextlib
import io
import os
from pathlib import Path
import runpy
import subprocess
import tempfile
import unittest
from unittest.mock import patch


class StageTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        (self.root / ".local").mkdir()
        (self.root / ".local/black-display.keystore").write_bytes(b"test fixture")
        (self.root / ".local/private.log").write_text("not an input")
        self.stage = runpy.run_path(str(Path(__file__).resolve().parents[1] / "stage-core"))["stage"]
        self.commands = []
        self.head, self.tree = "a"*40, "b"*40
        self.after, self.marker = self.head, self.tree
        self.enterContext(patch.dict(os.environ, ANDROID_HOME="sdk", GIT_INDEX_FILE="bad", BLACK_TEST_DISPLAY="0"))
        self.enterContext(patch.dict(self.stage.__globals__, ROOT=self.root, git=self.git))
        self.enterContext(patch("subprocess.run", side_effect=self.run_command))
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))

    def git(self, root, env, *args):
        self.assertNotIn("GIT_INDEX_FILE", env)
        self.assertNotIn("BLACK_TEST_DISPLAY", env)
        if args[0] == "rev-parse":
            if args[-1].endswith("^{tree}"):
                return self.tree
            return self.after if self.commands else self.head
        if args[0] == "clone":
            Path(args[-1]).mkdir()
        if args[0] == "checkout":
            self.assertEqual(args[-1], self.head)
        if args[0] == "write-tree":
            return self.tree

    def run_command(self, args, cwd, env, check):
        self.assertTrue(check)
        self.assertEqual(env["CARGO_BUILD_JOBS"], "4")
        self.commands.append(Path(args[0]).name)
        if args[0] == "tools/check-staged":
            self.assertFalse((cwd / ".local").is_symlink())
            self.assertFalse((cwd / ".local/private.log").exists())
            self.assertTrue((cwd / ".local/black-display.keystore").samefile(self.root / ".local/black-display.keystore"))
            self.assertEqual(args[1:3], ["--legion-apk", "--keep"])
            self.assertIn("--serial-suites", args)
            verified = cwd / "target/verify-test"
            for key in ("APK", "CLI"):
                path = verified / self.stage.__globals__[key]
                path.parent.mkdir(parents=True)
                path.write_bytes(key.encode())
            (verified / ".verified-tree").write_text(self.marker)
        if args[0] == "java":
            self.assertEqual(args[3].read_bytes(), b"CLI")
            args[4].write_bytes(b"signature")
        if args[0] == "tools/check-android-runtime":
            self.assertEqual(args[1].read_bytes(), b"APK")
            self.assertEqual(args[3].read_bytes(), b"CLI")

    def test_exact_verified_artifacts(self):
        self.stage("core-v2", True)
        self.assertEqual(self.commands, ["check-staged", "apksigner", "check-android-runtime", "java"])
        stage = self.root / ".local/stage"
        self.assertEqual((stage / f"black-android-arm64-{self.head}.sig").read_bytes(), b"signature")
        self.assertEqual((stage / f"DroidDeck-Black-{self.head}.apk").read_bytes(), b"APK")
        self.assertEqual((stage / f"black-android-arm64-{self.head}").read_bytes(), b"CLI")

    def test_ref_moved_or_verifier_checked_a_different_tree(self):
        for self.after, self.marker in (("c"*40, self.tree), (self.head, "d"*40)):
            self.commands.clear()
            with self.assertRaises(ValueError):
                self.stage("core-v2", False)
            self.assertFalse(list((self.root / ".local/stage").iterdir()))

    def test_never_follows_linked_signing_key(self):
        key = self.root / ".local/black-display.keystore"
        key.unlink()
        key.symlink_to("private.log")
        with self.assertRaisesRegex(ValueError, "signing key"):
            self.stage("core-v2", False)
        self.assertFalse(self.commands)

    def test_failed_verification_does_not_publish(self):
        with patch("subprocess.run", side_effect=subprocess.CalledProcessError(1, "test")):
            with self.assertRaises(subprocess.CalledProcessError):
                self.stage("core-v2", False)
        self.assertFalse(list((self.root / ".local/stage").iterdir()))
