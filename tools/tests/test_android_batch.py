from pathlib import Path
import os
import shutil
import subprocess
import tempfile
import unittest


class AndroidBatch(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        tools = self.root / "tools"
        tools.mkdir()
        shutil.copy(Path(__file__).resolve().parents[1] / "android-test", tools)
        shutil.copy(Path(__file__).resolve().parents[1] / "android-unit", tools)
        for name, script in [
            ("android-build", "exit 0"),
            ("adb", '''shift 2
case "$1" in
    push) echo "push $*" >>calls ;;
    shell) case "$2" in
        *mktemp*) echo /data/local/tmp/black.ABc12345 ;;
        *"./black-tests") echo "$2" >>calls; exit 1 ;;
        *"for file"*) echo batch >>calls; sh -c "true ${2#cd */black.ABc12345}" ;;
        "rm -rf "*) echo clean >>calls ;;
    esac ;;
esac'''),
        ]:
            (tools / name).write_text("#!/bin/sh\n" + script + "\n")
            (tools / name).chmod(0o755)
        (self.root / "black").write_text('#!/bin/sh\necho "executed $1"\ncase "$1" in bad.exe) exit 1;; fatal.exe) exit 2;; esac\nexit 0\n')
        (self.root / "black").chmod(0o755)

    def batch(self, first):
        env = dict(PATH=str(self.root / "tools") + os.pathsep + os.defpath, BLACK_TEST_BATCH="1")
        return subprocess.run(["tools/android-test", "device", "target/" + first, "target/ok.exe"],
                              cwd=self.root, env=env, capture_output=True, text=True)

    def test_one_push_and_shell_keep_guest_failures(self):
        result = self.batch("bad.exe")
        self.assertEqual(result.returncode, 1, result.stderr)
        self.assertIn("executed bad.exe\nTesting target/ok.exe\nexecuted ok.exe", result.stdout)
        calls = (self.root / "calls").read_text()
        self.assertEqual(calls.count("target/"), 3)
        self.assertIn("push target/bad.exe target/ok.exe", calls)
        self.assertTrue(calls.endswith("batch\nclean\n"))

    def test_unit_fixture_directory_is_private_and_cleaned_on_failure(self):
        env = dict(PATH=str(self.root / "tools") + os.pathsep + os.defpath, BLACK_TEST_SERIAL="device")
        result = subprocess.run(["tools/android-unit", "--run", "binary"],
                                cwd=self.root, env=env, capture_output=True, text=True)
        self.assertEqual(result.returncode, 1, result.stderr)
        calls = (self.root / "calls").read_text()
        remote = "/data/local/tmp/black.ABc12345"
        self.assertIn(f"cd {remote} && chmod 700 black-tests && TMPDIR={remote} ./black-tests", calls)
        self.assertTrue(calls.endswith("clean\n"))

    def test_tier_is_forwarded_to_the_guest_runner_and_checked_before_adb(self):
        env = dict(PATH=str(self.root / "tools") + os.pathsep + os.defpath,
                   BLACK_TEST_SERIAL="device", BLACK_TIER2="eager")
        subprocess.run(["tools/android-unit", "--run", "binary"], cwd=self.root, env=env, capture_output=True)
        self.assertIn("BLACK_TIER2=eager TMPDIR=", (self.root / "calls").read_text())
        env["BLACK_TIER2"] = "eager;exit"
        result = subprocess.run(["tools/android-test", "device", "ok.exe"], cwd=self.root,
                                env=env, capture_output=True)
        self.assertEqual(result.returncode, 2)

    def test_transport_error_aborts_and_file_names_are_restricted(self):
        result = self.batch("fatal.exe")
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertNotIn("executed ok.exe", result.stdout)
        self.assertEqual(self.batch("a;echo.exe").returncode, 2)
        self.assertEqual((self.root / "calls").read_text().count("batch"), 1)

    def test_prebuilt_cli_skips_cargo_and_missing_file_stops_before_adb(self):
        (self.root / "tools/android-build").unlink()
        env = dict(PATH=str(self.root / "tools") + os.pathsep + os.defpath, BLACK_TEST_BATCH="1")
        args = ["tools/android-test", "device", "--cli", "black copy", "target/a.exe", "target/b.exe"]
        result = subprocess.run(args, cwd=self.root, env=env, capture_output=True)
        self.assertEqual(result.returncode, 2)
        self.assertFalse((self.root / "calls").exists())
        (self.root / "black copy").touch()
        result = subprocess.run(args, cwd=self.root, env=env, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("push black copy /data/local/tmp/black.ABc12345/black", (self.root / "calls").read_text())
