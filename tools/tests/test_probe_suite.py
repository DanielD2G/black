import contextlib
import importlib.util
import io
import os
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

    def test_negative_probes_accept_the_values_behind_an_error_but_not_another_error(self):
        for line, expected in [("expired D3D12 UAV", True), ("expired D3D12 UAV: handle=1", True),
                               ("expired D3D12 UAVs", False), ("invalid", False), ("", False)]:
            run = subprocess.CompletedProcess([], 1, stdout=f"stopped: {line}\n")
            self.assertEqual(suite.check(["compute12-stale"], "negative", run), expected, line)

    def test_a_parallel_failure_runs_again_alone_before_it_counts(self):
        calls = []
        def execute(cmd, **kwargs):
            if cmd[0] == "target/mac/release/black":
                name = Path(cmd[-1]).stem
                calls.append(name)
                good = name == "registry" and calls.count(name) == 2
                return subprocess.CompletedProcess(cmd, 0, stdout="returned " + ("0x2a" if good else "0x1") + "\n")
        self.run_mock.side_effect = execute
        self.assertEqual(suite.main("mac", ["registry"]), 0)
        self.assertEqual(calls, ["registry"] * 2)
        self.assertIn("(alone)", self.stdout.getvalue())
        self.assertEqual(suite.main("mac", ["gdi"]), 1)
        self.assertEqual(calls[2:], ["gdi"] * 2)

    def test_reuse_rebuilds_a_probe_whose_shared_header_changed(self):
        (self.root / "probes").mkdir()
        (self.root / "target" / "ia12-r16.d").write_text(
            "target/ia12-r16.exe: probes/triangle12.c \\\n probes/ia12.h\n")
        source, header = (self.root / "probes" / n for n in ("triangle12.c", "ia12.h"))
        source.touch()
        header.touch()
        binary = self.root / "target" / "ia12-r16.exe"
        binary.touch()
        for path, time in ((source, 1), (binary, 2), (header, 1)):
            os.utime(path, (time, time))
        self.assertEqual(list(suite.outdated(["ia12-r16"])), [])
        os.utime(header, (3, 3))
        self.assertEqual(list(suite.outdated(["ia12-r16"])), ["ia12-r16"])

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

    def test_reuse_rebuilds_stale_sync_before_running_without_rebuilding_current_pe(self):
        (self.root / "probes").mkdir()
        for name in ("sync", "registry"):
            source = self.root / "probes" / f"{name}.c"
            binary = self.root / "target" / f"{name}.exe"
            source.touch()
            binary.touch()
            os.utime(source, (2, 2))
            os.utime(binary, (1, 1) if name == "sync" else (3, 3))
        self.run_mock.return_value = subprocess.CompletedProcess([], 0, stdout="returned 0x2a")
        self.assertEqual(suite.main("mac", ["--reuse-pe", "sync", "registry"]), 0)
        commands = [call.args[0] for call in self.run_mock.call_args_list]
        self.assertEqual(commands[1], ["tools/build-probe", "--parallel", "sync"])
        self.assertEqual(commands[-1], ["target/mac/release/black", "target/sync.exe"])

    def test_reuse_builds_a_new_probe_on_the_mac(self):
        (self.root / "target" / "registry.exe").touch()
        self.run_mock.return_value = subprocess.CompletedProcess([], 0, stdout="returned 0x2a")
        suite.main("mac", ["--reuse-pe", "gdi", "registry"])
        commands = [call.args[0] for call in self.run_mock.call_args_list]
        self.assertEqual(commands[1], ["tools/build-probe", "--parallel", "gdi"])

    def test_missing_or_unknown_input_fails_before_device_access(self):
        for name in ("wait11", "unknown"):
            with self.assertRaises(SystemExit) as caught:
                suite.main("android", ["test", name, "--reuse-pe"])
            self.assertEqual(caught.exception.code, 2)
        self.run_mock.assert_not_called()

    def test_mac_network_is_opt_in_only_for_the_loopback_probe(self):
        choices = []
        def execute(cmd, **kwargs):
            if cmd[0] == "target/mac/release/black":
                name = Path(cmd[-1]).stem
                choices.append((name, kwargs["env"]["BLACK_NET"]))
                return subprocess.CompletedProcess(cmd, 0, stdout="returned " + suite.PROBES["normal"][name] + "\n")
        self.run_mock.side_effect = execute
        self.assertEqual(suite.main("mac", ["winsock", "winsock-host", "wininet"]), 0)
        self.assertCountEqual(choices, [("winsock", "0"), ("winsock-host", "1"), ("wininet", "0")])

    def test_android_keeps_testing_after_mismatches_and_reports_actual_counts(self):
        cli = self.root / "black copy"
        cli.touch()
        for name in ("registry", "gdi", "wait11"):
            (self.root / "target" / f"{name}.exe").touch()
        self.run_mock.side_effect = [
            subprocess.CompletedProcess([], 1, stdout="Testing target/gdi.exe\nstopped: device error\n"
                                        "Testing target/registry.exe\nreturned 0x2a\n"),
            subprocess.CompletedProcess([], 0, stdout="Testing target/wait11.exe\nreturned 0x8\n"),
        ]
        args = ["test", "--cli", str(cli), "--reuse-pe", "registry", "gdi", "wait11"]
        with contextlib.redirect_stderr(io.StringIO()) as stderr:
            self.assertEqual(suite.main("android", args), 1)
        self.assertIn("FAIL gdi expected returned 0x47444931", stderr.getvalue())
        self.assertIn("stopped: device error", stderr.getvalue())
        self.assertIn("android 2/3 probes passed", self.stdout.getvalue())
        self.assertEqual(self.run_mock.call_args.args[0],
                         ["tools/android-test", "test", "--cli", str(cli.resolve()), "target/wait11.exe"])

    def test_adreno_profile_checks_bgra_channels_and_does_not_leak_to_other_probes(self):
        envs = {}
        def execute(cmd, **kwargs):
            if cmd[0] == "target/mac/release/black":
                name = Path(cmd[-1]).stem
                env = envs[name] = kwargs["env"]
                if "BLACK_LAB_CAPTURE" in env:
                    (Path(env["BLACK_LAB_CAPTURE"]) / "frame-1.rgba").write_bytes(image)
                return subprocess.CompletedProcess(cmd, 0, stdout="returned " + suite.PROBES["offscreen"][name])
        self.run_mock.side_effect = execute
        red, blue = bytes((255, 0, 0, 255)) * 32, bytes((0, 0, 255, 255)) * 32
        image = (red + blue) * 64
        self.assertEqual(suite.main("mac", ["swapbgra12", "presentbgra"]), 0)
        self.assertEqual(envs["swapbgra12"]["BLACK_VULKAN_PROFILE"], "adreno840")
        self.assertNotIn("BLACK_VULKAN_PROFILE", envs["presentbgra"])
        self.assertNotIn("BLACK_LAB_CAPTURE", envs["presentbgra"])
        image = (blue + red) * 64
        self.assertEqual(suite.main("mac", ["--adreno", "swapbgra12", "presentbgra"]), 1)
        self.assertEqual(envs["presentbgra"]["BLACK_VULKAN_PROFILE"], "adreno840")

    def test_android_incomplete_batches_and_build_failures_still_abort(self):
        for name in ("registry", "gdi", "wait11"):
            (self.root / "target" / f"{name}.exe").touch()
        for rc, output in [(1, "Testing target/gdi.exe\nreturned 0x3\n"), (101, "build error")]:
            self.run_mock.reset_mock()
            self.run_mock.return_value = subprocess.CompletedProcess([], rc, stdout=output)
            self.assertEqual(suite.main("android", ["test", "--reuse-pe", "registry", "gdi", "wait11"]), 1)
            self.run_mock.assert_called_once()

    def test_android_and_mac_share_inputs_except_host_loopback(self):
        self.assertEqual(suite.main("android", ["test", "--list"]), 0)
        android = self.stdout.getvalue()
        self.stdout.seek(0)
        self.stdout.truncate()
        self.assertEqual(suite.main("mac", ["--list"]), 0)
        self.assertIn("wait11", android)
        mac = self.stdout.getvalue().splitlines()
        local = suite.MAC_ONLY
        self.assertCountEqual([line.split()[0] for line in mac if line.split()[0] in local], local)
        self.assertEqual([line for line in mac if line.split()[0] not in local], android.splitlines())
        for name in local:
            with self.assertRaises(SystemExit) as caught:
                suite.main("android", ["test", name])
            self.assertEqual(caught.exception.code, 2)
        self.run_mock.assert_not_called()
