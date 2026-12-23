import importlib.util
import os
from pathlib import Path
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location("lab", Path(__file__).resolve().parents[1] / "lab.py")
lab = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lab)


class DisplayLaunch(unittest.TestCase):
    def test_foreground_requires_offer_and_explicit_request(self):
        for foreground, offer in (("0", "12" * 34), ("1", ""), ("1", "12" * 34)):
            with (self.subTest(foreground=foreground, offer=bool(offer)),
                  mock.patch.dict(os.environ, BLACK_TEST_FOREGROUND=foreground),
                  mock.patch.object(lab, "shell") as shell,
                  mock.patch.object(lab, "pair") as pair):
                lab.launch("test", lambda script: offer, "/tmp/black")
                if foreground == "1" and offer:
                    shell.assert_called_once_with("test", "am", "start", "-W", "-n",
                                                  "com.danielg.droiddeck.black/.BlackActivity")
                else:
                    shell.assert_not_called()
                self.assertEqual(pair.call_count, int(bool(offer)))

    def test_art_restores_only_boot_paths(self):
        values = ("ANDROID_ROOT=/system\nANDROID_DATA=/data\nANDROID_ART_ROOT=/apex/com.android.art\n"
                  "ANDROID_I18N_ROOT=/apex/com.android.i18n\nANDROID_TZDATA_ROOT=/apex/com.android.tzdata\n"
                  "BOOTCLASSPATH=/system/x.jar:/apex/com.android.art/javalib/y.jar")
        with mock.patch.object(lab, "shell", return_value=values) as shell:
            self.assertEqual(lab.art_environment("test"), values.splitlines())
            for bad in ("", values + "\nLD_PRELOAD=/data/x", values + ";echo", values + ":relative"):
                shell.return_value = bad
                with self.assertRaises(RuntimeError):
                    lab.art_environment("test")

    def test_local_gpu_uses_verified_apk_without_an_offer(self):
        apk = "/data/app/id/base.apk"
        with (mock.patch.object(lab, "verify", return_value=apk) as verify,
              mock.patch.object(lab, "art_environment", return_value=["ANDROID_ROOT=/system"]),
              mock.patch.object(lab, "shell") as shell,
              mock.patch.dict(os.environ, BLACK_TEST_FOREGROUND="1")):
            local = lab.local_launcher("test")
            verify.assert_called_once_with("test")
            shell.assert_called_once_with("test", "am", "start", "-W", "-n",
                                          f"{lab.PACKAGE}/.BlackActivity")
        script = lab.bootstrap("/tmp/probe", b"pe", local)
        compile("if True:\n" + script, "<local>", "exec")
        self.assertIn("BLACK_LOCAL_GPU", script)
        self.assertIn(apk, script)
        self.assertIn(f"{lab.PACKAGE}.LocalGpu", script)
        self.assertNotIn("offer", script)
        self.assertNotIn("BLACK_LAB_DIR", script)
        legacy = lab.bootstrap("/tmp/probe", b"pe")
        compile("if True:\n" + legacy, "<lab>", "exec")
        self.assertIn("BLACK_LAB_DIR", legacy)
        self.assertIn('BLACK_LOCAL_GPU="0"', legacy)
        self.assertNotIn("LocalGpu", legacy)

    def test_local_probe_must_report_completed_frames(self):
        with mock.patch.multiple(lab, D3D12=True, TEXTURED=False, FILTERED=False):
            result = "returned 0xd1200708\nexit=0"
            for prefix in ("", "display frames=1800 fps=100\n", "display local frames=1799 api=12\n"):
                with self.assertRaises(RuntimeError):
                    lab.validate(prefix + result, local=True)
            lab.validate("display local frames=1800 api=12\n" + result, local=True)
