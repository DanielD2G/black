import contextlib
import importlib.util
import io
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock


spec = importlib.util.spec_from_file_location("probe_suite", Path(__file__).resolve().parents[1] / "probe-suite.py")
suite = importlib.util.module_from_spec(spec)
spec.loader.exec_module(suite)


class TestProbeSuite(unittest.TestCase):
    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        (self.root / "target").mkdir()
        self.enterContext(mock.patch.object(suite, "ROOT", self.root))
        self.run_mock = self.enterContext(mock.patch.object(suite.subprocess, "run"))
        self.stdout = self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.enterContext(contextlib.redirect_stderr(io.StringIO()))

    def test_pressure_probe_rejects_recompilation_even_with_correct_result(self):
        for log, expected in [("compiled_blocks=66642", True), ("compiled_blocks=196708", False),
                              ("compiled_blocks=0", False), ("", False)]:
            run = subprocess.CompletedProcess([], 0, stdout=log + "\nreturned 0x30060\n")
            self.assertEqual(suite.check(["jitset-pressure"], "normal", run), expected)

    def test_breakpoint_diagnostics_stay_bounded_and_unhandled_exceptions_are_reported(self):
        marker = "returned 0x494e5433\n"
        for stdout, stderr, expected in [
            (marker, None, True),
            (marker, "black-inventory\tkernel32.dll!AddVectoredExceptionHandler\n", True),
            ("fault\n" * 1024 + marker, None, False),
            (marker, "fault\n" * 1024, False),
        ]:
            result = subprocess.CompletedProcess([], 0, stdout=stdout, stderr=stderr)
            self.assertEqual(suite.check(["breakpoints"], "normal", result), expected)
        failure = "stopped: unhandled guest exception 0x80000003: int3\n"
        for output, expected in [(failure, True), ("", False), (failure * 2, False)]:
            result = subprocess.CompletedProcess([], 1, stdout=output)
            self.assertEqual(suite.check(["break-unhandled"], "negative", result), expected)

    def test_android_reuses_inputs_and_splits_presentation(self):
        for name in ("registry", "wait11"):
            (self.root / "target" / f"{name}.exe").touch()
        self.run_mock.side_effect = [subprocess.CompletedProcess([], 0, stdout="returned " + v)
                                     for v in ("0x2a", "0x8")]
        result = suite.main("android", ["test", "--reuse-pe", "wait11", "registry.exe"])
        self.assertEqual(result, 0)
        self.assertEqual(self.run_mock.call_count, 2)
        for call, name in zip(self.run_mock.call_args_list, ("registry", "wait11")):
            self.assertEqual(call.args[0], ["tools/android-test", "test", f"target/{name}.exe"])
        self.assertEqual(self.run_mock.call_args.kwargs["env"]["BLACK_OFFSCREEN"], "1")
        self.assertEqual(self.run_mock.call_args.kwargs["env"]["BLACK_TEST_BATCH"], "1")

    def test_missing_or_unknown_input_fails_before_device_access(self):
        for name in ("wait11", "unknown"):
            with self.assertRaises(SystemExit) as caught:
                suite.main("android", ["test", name, "--reuse-pe"])
            self.assertEqual(caught.exception.code, 2)
        self.run_mock.assert_not_called()

    def test_android_and_mac_share_inputs_except_cgl(self):
        self.assertEqual(suite.main("android", ["test", "--list"]), 0)
        android = self.stdout.getvalue()
        self.stdout.seek(0)
        self.stdout.truncate()
        self.assertEqual(suite.main("mac", ["--list"]), 0)
        self.assertIn("wait11", android)
        mac = self.stdout.getvalue().splitlines()
        self.assertEqual([line.split()[0] for line in mac if line.startswith("wgl ")], ["wgl"])
        self.assertEqual([line for line in mac if not line.startswith("wgl ")], android.splitlines())
        with self.assertRaises(SystemExit) as caught:
            suite.main("android", ["test", "wgl"])
        self.assertEqual(caught.exception.code, 2)
        self.run_mock.assert_not_called()
