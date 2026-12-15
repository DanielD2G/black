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
        for name, script in [
            ("android-build", "exit 0"),
            ("adb", '''shift 2
case "$1" in
    push) echo "push $*" >>calls ;;
    shell) case "$2" in
        *mktemp*) echo /data/local/tmp/black.ABc12345 ;;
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

    def test_transport_error_aborts_and_file_names_are_restricted(self):
        result = self.batch("fatal.exe")
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertNotIn("executed ok.exe", result.stdout)
        self.assertEqual(self.batch("a;echo.exe").returncode, 2)
        self.assertEqual((self.root / "calls").read_text().count("batch"), 1)
