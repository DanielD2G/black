import contextlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import steamroid


class TestSteamroid(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        (self.root / "tools").mkdir()
        (self.root / "tools/droiddeckctl").touch()
        self.enterContext(mock.patch.dict(os.environ, {"STEAMROID": str(self.root)}, clear=True))
        self.enterContext(mock.patch.object(steamroid, "LOCK_ROOT", self.root))
        self.run = self.enterContext(mock.patch.object(steamroid.subprocess, "run", side_effect=self.device))
        self.result = subprocess.CompletedProcess([], 0, "", "")

    def device(self, command, **kwargs):
        self.env = kwargs["env"]
        return self.result

    def test_uses_the_test_application_unless_told_otherwise(self):
        steamroid.shell("tablet", "true")
        self.assertEqual(self.run.call_args.args[0],
                         [str(self.root / "tools/droiddeckctl"), "--serial", "tablet", "adb", "shell", "true"])
        self.assertEqual((self.env["ADB_SERIAL"], self.env["DROIDDECK_PACKAGE"]), ("tablet", "com.danielg.steamroid.dev"))
        with mock.patch.dict(os.environ, DROIDDECK_PACKAGE="com.danielg.steamroid"):
            self.assertIn("/com.danielg.steamroid/files/black-lab/", steamroid.Lab("tablet", "x").path)
        with mock.patch.dict(os.environ, DROIDDECK_PACKAGE="a; rm"), self.assertRaises(ValueError):
            steamroid.package()

    def test_a_missing_reservation_is_explained_and_leaves_no_lock(self):
        self.result = subprocess.CompletedProcess([], 2, json.dumps({"error": {"message": "reserve the device first"}}), "")
        with self.assertRaisesRegex(RuntimeError, "reserve the device first"), steamroid.tablet_lock("tablet"):
            self.fail("entered without a reservation")
        self.assertFalse((self.root / "droiddeck-tablet.lock").exists())

    def test_the_lock_checks_the_reservation_again_only_after_a_while(self):
        with mock.patch.object(steamroid.time, "monotonic", side_effect=[0, 10, 100, 100]):
            with steamroid.tablet_lock("tablet") as check:
                self.assertEqual(self.run.call_count, 1)
                check()
                self.assertEqual(self.run.call_count, 1)
                check()
                self.assertEqual(self.run.call_count, 2)

    def test_emulators_need_no_reservation(self):
        with steamroid.tablet_lock("emulator-5554"):
            pass
        self.run.assert_not_called()

    def test_an_open_game_is_not_idle(self):
        steamroid.require_idle("tablet")
        self.result.stdout = "/system/bin/linker64 /data/app/black Hades2.exe\n"
        with self.assertRaisesRegex(RuntimeError, "game is open"):
            steamroid.require_idle("tablet")

    def test_files_of_a_folder_with_spaces_in_their_names(self):
        self.result.stdout = "Resolved ADB serial: tablet\n12 1700000000 ./a b.bin\r\n3 5 ./out/c\n"
        self.assertEqual(steamroid.Lab("tablet", "x").files(), {"a b.bin": (12, 1700000000), "out/c": (3, 5)})

    def test_folder_names_cannot_leave_the_lab(self):
        for name in ("", "../x", "a b", "x;y", "/x"):
            with self.assertRaises(ValueError):
                steamroid.Lab("tablet", name)

    def test_what_the_app_wrote_is_deleted_by_the_app(self):
        with contextlib.redirect_stderr(io.StringIO()) as err:
            steamroid.Lab("tablet", "run-1").remove()
            self.assertEqual(err.getvalue(), "")
            self.assertIn("content://com.danielg.steamroid.dev.play --method clear --arg run-1", self.run.call_args.args[0][-1])
            self.result.stdout = "LEFT\n"
            steamroid.Lab("tablet", "run-1").remove()
        self.assertIn("run-1 stays on the device", err.getvalue())

    def test_play_needs_an_answer(self):
        self.result.stdout = 'notes\n{"ok": true, "fps": 60}\n'
        self.assertEqual(steamroid.play("tablet", "hades"), (0, {"ok": True, "fps": 60}))
        self.result = subprocess.CompletedProcess([], 3, "", "")
        with self.assertRaisesRegex(RuntimeError, "ended with 3"):
            steamroid.play("tablet", "hades")


if __name__ == "__main__":
    unittest.main()
