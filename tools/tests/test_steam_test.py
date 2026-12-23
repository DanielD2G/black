import contextlib
import importlib.machinery
import importlib.util
import io
import json
import os
from pathlib import Path, PurePosixPath
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
loader = importlib.machinery.SourceFileLoader("steam_test", str(Path(__file__).resolve().parents[1] / "steam-test"))
steam = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
with mock.patch.dict(os.environ, {}, clear=True):
    loader.exec_module(steam)

WORK = "/root/.cache/black-testing"
OPT = f"/bin/bash {WORK}/start %command%"
SESSION = dict(id=42, phase="READY", mode="steam")
STATUS = [True] * 4 + [steam.STEAM + "/steamapps/common/Test", False]


class TestDisplayMode(unittest.TestCase):
    def test_render_scale_can_use_fused_or_compositor_output(self):
        for mode in ("fsr1-fused", "surface", "cubic"):
            env = {"BLACK_UPSCALE": mode, "BLACK_RENDER_SCALE": ".75"}
            with self.subTest(mode=mode), mock.patch.dict(os.environ, env, clear=True):
                module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
                loader.exec_module(module)
                self.assertEqual(module.UPSCALE, mode)
                self.assertIsNone(module.OUTPUT_SIZE)

    def test_upscale_values_are_validated_before_launch(self):
        for key, values in {
            "BLACK_UPSCALE": ("fsr1", "bilinear", "", "fsr", "fsr1;exit"),
            "BLACK_OUTPUT_SIZE": ("3040x1904", "4096x1", "0x1", "4097x1", "320x200@60", "1x2;exit"),
            "BLACK_SHARPNESS": (".5", "1.00", "-0.01", "1.01", "nan", "1;exit"),
        }.items():
            for i, value in enumerate(values):
                with self.subTest(key=key, value=value), mock.patch.dict(os.environ, {key: value}, clear=True):
                    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
                    if i < 2:
                        loader.exec_module(module)
                    else:
                        with self.assertRaisesRegex(SystemExit, "invalid " + key):
                            loader.exec_module(module)

    def test_local_by_default_with_explicit_lab_and_headless_modes(self):
        for env, expected in [
            ({}, (True, True)),
            ({"BLACK_TEST_DISPLAY": "1"}, (True, True)),
            ({"BLACK_TEST_DISPLAY": "1", "BLACK_OFFSCREEN": "1"}, (True, True)),
            ({"BLACK_LOCAL_GPU": "0"}, (True, False)),
            ({"BLACK_TEST_DISPLAY": "0"}, (False, False)),
            ({"BLACK_OFFSCREEN": "1"}, (False, False)),
        ]:
            with self.subTest(env=env), mock.patch.dict(os.environ, env, clear=True):
                module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
                loader.exec_module(module)
                self.assertEqual((module.DISPLAY, module.LOCAL_GPU), expected)

    def test_scale_is_bounded_by_the_rounded_virtual_mode(self):
        for value in ("", "0", "1;exit", "1e0", "-1", "NaN", "1.5.0", "0.1", "2"):
            env = {"BLACK_RENDER_SCALE": value, "BLACK_DISPLAY_MODE": "3040x1904@165"}
            with self.subTest(value=value), mock.patch.dict(os.environ, env, clear=True):
                module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
                with self.assertRaisesRegex(SystemExit, "invalid BLACK_RENDER_SCALE"):
                    loader.exec_module(module)
        for value in (".5", "1", "2.0"):
            with self.subTest(value=value), mock.patch.dict(os.environ, {"BLACK_RENDER_SCALE": value}, clear=True):
                module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
                loader.exec_module(module)
                self.assertEqual(module.RENDER_SCALE, value)

    def test_rejects_invalid_modes_before_accessing_the_device(self):
        for value in ("3040x1904@0", "9999x1904@165", "1920x1080@60;exit", "320x200@+30", "800x600"):
            with self.subTest(value=value), mock.patch.dict(os.environ, {"BLACK_DISPLAY_MODE":value}, clear=True):
                module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
                with self.assertRaisesRegex(SystemExit, "invalid BLACK_DISPLAY_MODE"):
                    loader.exec_module(module)


class TestLaunch(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.enterContext(mock.patch.dict(os.environ, {}, clear=True))
        self.enterContext(mock.patch.multiple(
            steam, ROOT=self.root, serial="test", appid=123, filename=PurePosixPath("Game.exe"),
            LOCAL_GPU=False, DISPLAY=False, create=True
        ))
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))

    def test_program_data_upload_selects_only_private_runtime_libraries(self):
        base = self.root / "Shared"
        folder = base / "Vendor Inc" / "1.2"
        folder.mkdir(parents=True)
        (folder / "Runtime.DLL").write_bytes(b"fixture")
        (folder / "preferences.json").write_bytes(b"excluded")
        self.assertEqual(list(steam.program_libraries(base)),
                         [("ProgramData/Vendor Inc/1.2/Runtime.DLL", b"fixture")])
        (folder / "redirect").symlink_to(self.root)
        with self.assertRaises(ValueError):
            list(steam.program_libraries(base))
        (folder / "redirect").unlink()
        (folder / "hardlink.dll").hardlink_to(folder / "Runtime.DLL")
        with self.assertRaises(ValueError):
            list(steam.program_libraries(base))

    def test_failure_after_steam_launch_restores_before_cleanup(self):
        self.check_launch_cleanup(False)

    def test_display_queue_only_applies_to_display_runs(self):
        self.check_launch_cleanup(True)

    def test_local_gpu_selects_binder_for_the_game_and_disables_lab_commands(self):
        lab = mock.Mock()
        lab.local_launcher.return_value = ("/data/app/id/base.apk",
                                           ["/system/bin/app_process", "/system/bin", "test.LocalGpu"])
        with mock.patch.multiple(steam, LOCAL_GPU=True, lab=lab, create=True):
            self.check_launch_cleanup(True)
            lab.local_launcher.assert_called_once_with("test")
            lab.launch.assert_not_called()

    def check_launch_cleanup(self, display):
        self.enterContext(mock.patch.object(steam, "DISPLAY", display))
        self.enterContext(mock.patch.dict(os.environ, BLACK_OFFSCREEN="1"))
        self.enterContext(mock.patch.dict(os.environ, BLACK_LAB_BUFFERED11="1"))
        self.enterContext(mock.patch.dict(os.environ, BLACK_LAB_COOPERATIVE12="1"))
        events = []

        def native(code):
            compile(code, "<native>", "exec")
            if "tempfile.mkdtemp" in code:
                return WORK
            if "run.log" in code:
                self.assertEqual(steam.option_record().read_text(), OPT)
                raise RuntimeError("Steam did not start Black")
            self.assertIn("shutil.rmtree", code)
            self.assertFalse(steam.option_record().exists())
            events.append("clean")

        self.enterContext(mock.patch.object(steam, "ctl", return_value={"session": SESSION}))
        self.enterContext(mock.patch.object(steam, "client", side_effect=[STATUS, "empty", "test"]))
        self.enterContext(mock.patch.object(steam, "native", side_effect=native))
        self.enterContext(mock.patch.object(steam, "launch_option", side_effect=lambda a, b, s: events.append((a, b))))
        upload = self.enterContext(mock.patch.object(steam, "upload"))
        self.enterContext(mock.patch.object(steam, "PROCESSORS", "2"))
        self.enterContext(mock.patch.object(steam, "DISPLAY_MODE", "3040x1904@165"))
        self.enterContext(mock.patch.object(steam, "RENDER_SCALE", "0.75"))
        self.enterContext(mock.patch.multiple(steam, UPSCALE="fsr1", OUTPUT_SIZE="3040x1904", SHARPNESS="0.5"))
        self.enterContext(mock.patch.dict(os.environ, BLACK_LOAD_STATS="1"))
        with self.assertRaisesRegex(RuntimeError, "did not start"):
            steam.run()
        self.assertIn("timeout -k 1 40", upload.call_args.kwargs["startup"])
        self.assertIn("export BLACK_LOAD_STATS=1", upload.call_args.kwargs["startup"])
        self.assertIn("export BLACK_PROCESSORS=2", upload.call_args.kwargs["startup"])
        self.assertIn("export BLACK_DISPLAY_MODE=3040x1904@165", upload.call_args.kwargs["startup"])
        self.assertIn("export BLACK_RENDER_SCALE=0.75", upload.call_args.kwargs["startup"])
        self.assertIn("export BLACK_UPSCALE=fsr1", upload.call_args.kwargs["startup"])
        self.assertIn("export BLACK_OUTPUT_SIZE=3040x1904", upload.call_args.kwargs["startup"])
        self.assertIn("export BLACK_SHARPNESS=0.5", upload.call_args.kwargs["startup"])
        self.assertIn("unset BLACK_LAB_DIR BLACK_OFFSCREEN", upload.call_args.kwargs["startup"])
        self.assertEqual("export BLACK_OFFSCREEN=1" in upload.call_args.kwargs["startup"], not display)
        if steam.LOCAL_GPU:
            script = upload.call_args.kwargs["startup"]
            self.assertIn("BLACK_LOCAL_GPU=1 CLASSPATH=/data/app/id/base.apk", script)
            self.assertIn("app_process /system/bin test.LocalGpu /system/bin/linker64", script)
            self.assertNotIn("export BLACK_LAB_DIR", script)
            display = False
        else:
            script = upload.call_args.kwargs["startup"]
            self.assertIn("export BLACK_LOCAL_GPU=0", script)
            self.assertEqual("export BLACK_LAB_DIR" in script, display)
        self.assertEqual("export BLACK_LAB_BUFFERED11=1" in upload.call_args.kwargs["startup"], display)
        self.assertEqual("export BLACK_LAB_COOPERATIVE12=1" in upload.call_args.kwargs["startup"], display)
        self.assertEqual(events, [("", OPT), (OPT, ""), "clean"])

    def test_bench_requires_cloud_off_before_staging(self):
        events = self.controller([STATUS, False])
        with mock.patch.object(steam, "native") as native, self.assertRaisesRegex(RuntimeError, "Steam Cloud"):
            steam.run(steam.bench.read())
        native.assert_not_called()
        self.assertEqual(events, ["state", "read", "read"])

    def test_bench_rechecks_cloud_and_restores_options_before_launch(self):
        events = self.controller([STATUS, True, "empty", True, "test", False, "test", True, "empty"])
        recording = steam.bench.read()
        with mock.patch.object(steam, "upload") as upload, mock.patch.object(steam, "native", side_effect=[WORK, ""]), \
                mock.patch.dict(os.environ, steam.bench.FLAGS), self.assertRaisesRegex(RuntimeError, "Steam Cloud"):
            steam.run(recording)
        self.assertNotIn("launch", events)
        self.assertIn("restore", events)
        self.assertFalse(steam.option_record().exists())
        self.assertEqual(upload.call_args.kwargs["recording"], recording)
        script = upload.call_args.kwargs["startup"]
        for flag in ("BLACK_LOAD_STATS", "BLACK_LOAD_THREADS", "BLACK_TIER2_STATS"):
            self.assertIn(f"export {flag}=1", script)
        self.assertIn('export HOME="$root' + WORK + '/home"', script)
        self.assertIn('export BLACK_BENCH_FILE="$root' + WORK + '/input.pad"', script)
        self.assertIn("unset WINEPREFIX STEAM_COMPAT_DATA_PATH", script)
        self.assertNotIn("export BLACK_FRAME_DIR", script)

    def test_bench_pair_reuses_translations_without_profile_state(self):
        def local(script):
            exec(script.replace("/root/.cache/", str(self.root) + "/"), {})

        with mock.patch.object(steam, "native", side_effect=local):
            os.environ["BLACK_BENCH_AOT"] = "warm:../data"
            with self.assertRaises(ValueError):
                steam.prepare_pair(WORK)
            for mode in ("cold", "warm"):
                os.environ["BLACK_BENCH_AOT"] = mode + ":" + "a" * 32
                work = self.root / mode
                work.mkdir()
                clear = steam.prepare_pair(str(work))
                profile = work / "home"
                key = profile / ".local/share/black/n2.key"
                if mode == "cold":
                    self.assertIsNone(clear)
                    self.assertEqual(key.stat().st_size, 32)
                    self.assertEqual(key.stat().st_mode & 0o077, 0)
                    self.assertTrue((key.parent.parent / "shaders").is_dir())
                    (profile / "private").touch()
                else:
                    self.assertTrue(clear)
                    self.assertTrue(key.exists())
                    self.assertFalse((profile / "private").exists())

    def test_bench_rejects_external_data_and_export_modes(self):
        self.controller([STATUS] * 3)
        for option in ("BLACK_TEST_FRAMES", "BLACK_TEST_SHADER_BATCH", "BLACK_GAME_ARGS"):
            with mock.patch.dict(os.environ, {option: "1"}), self.assertRaisesRegex(ValueError, "isolated"):
                steam.run(steam.bench.read())

    def test_unrelated_options_are_never_overwritten(self):
        steam.remember_option(OPT)
        with mock.patch.object(steam, "client", return_value="other") as client:
            with self.assertRaisesRegex(RuntimeError, "left untouched"):
                steam.restore_option(SESSION)
            client.assert_called_once()
        self.assertEqual(steam.option_record().read_text(), OPT)

    def controller(self, replies, session=SESSION):
        events = []
        replies = iter(replies)

        def run(args, **kwargs):
            method = args[3]
            if method == "cdp":
                script = args[-1]
                if "SetAppLaunchOptions(" in script:
                    self.assertEqual(steam.option_record().read_text(), OPT)
                    self.assertIn("strLaunchOptions!==", script)
                    events.append("restore" if 'SetAppLaunchOptions(id,"")' in script else "set")
                else:
                    events.append("read")
                value = next(replies)
                if isinstance(value, Exception):
                    raise value
                if type(value) is int:
                    return subprocess.CompletedProcess(args, value, "PRIVATE", "PRIVATE")
                response = {"ok": True, "value": value}
                self.assertLessEqual(kwargs["timeout"], 8)
            else:
                self.assertIn(method, ("state", "launch"))
                events.append(method)
                response = {"ok": True, "session": session}
            return subprocess.CompletedProcess(args, 0, json.dumps(response))

        self.enterContext(mock.patch.object(steam.subprocess, "run", side_effect=run))
        return events

    def test_waits_for_library_metadata_without_replaying_a_write(self):
        pending = [None, False, True, True, "", False]
        events = self.controller([pending, STATUS])
        with mock.patch.object(steam.time, "sleep"):
            self.assertEqual(steam.read_client(SESSION, idle=True), STATUS)
        self.assertEqual(events, ["read", "state", "read"])

    def test_never_waits_out_a_running_game_or_foreign_launch_options(self):
        busy = [True, True, False, True, "", True]
        custom = [False, True, True, False, "", False]
        events = self.controller([busy, custom])
        with mock.patch.object(steam.time, "sleep") as wait:
            for status in (busy, custom):
                self.assertEqual(steam.read_client(SESSION, idle=True), status)
            wait.assert_not_called()
        self.assertEqual(events, ["read", "read"])

    def test_missing_subscription_stays_blocked_after_bounded_metadata_reads(self):
        status = [True, True, False, True, STATUS[4], False]
        now = [0]
        events = self.controller([status] * 40)
        with (mock.patch.object(steam.time, "sleep", side_effect=lambda delay: now.__setitem__(0, now[0]+delay)),
              mock.patch.object(steam.time, "monotonic", side_effect=lambda: now[0])):
            with self.assertRaisesRegex(RuntimeError, "owned, subscribed"):
                steam.run()
        self.assertEqual(now[0], 8)
        self.assertEqual(set(events), {"read", "state"})
        self.assertFalse(steam.option_record().exists())

    def test_preflight_waits_after_upload_then_verifies_each_write_without_replaying(self):
        events = self.controller([
            STATUS, 2, None, "empty", 2, "empty", "test",
            2, "test", subprocess.TimeoutExpired("PRIVATE", 8), 2, "empty",
        ])
        self.enterContext(mock.patch.object(steam, "upload", side_effect=lambda *a, **k: events.append("upload")))
        self.enterContext(mock.patch.object(steam, "native", side_effect=[WORK, "", ""]))
        self.enterContext(mock.patch.object(steam, "report", return_value="exit=0"))
        self.enterContext(mock.patch.object(steam.time, "sleep"))
        steam.run()
        self.assertEqual([e for e in events if e != "state"], [
            "read", "upload", "read", "read", "read", "set", "read", "read",
            "launch", "read", "read", "restore", "read", "read",
        ])
        self.assertFalse(steam.option_record().exists())

    def test_ready_recovery_performs_no_sleep_and_uses_one_compare_and_set(self):
        steam.remember_option(OPT)
        os.environ["BLACK_TEST_RECOVER"] = "1"
        events = self.controller(["test", True, "empty"])
        with mock.patch.object(steam.time, "sleep") as sleep:
            steam.run()
        sleep.assert_not_called()
        self.assertEqual(events, ["state", "read", "restore", "read"])
        self.assertFalse(steam.option_record().exists())

    def test_recovery_waits_even_with_focus_and_only_clears_verified_record(self):
        steam.remember_option(OPT)
        os.environ["BLACK_TEST_RECOVER"] = "1"
        events = self.controller([2, "empty"], dict(SESSION, focus={"focusableApps": [123]}))
        with mock.patch.object(steam.time, "sleep"):
            steam.run()
        self.assertEqual(events, ["state", "read", "state", "read"])
        self.assertFalse(steam.option_record().exists())

    def test_uncertain_restore_timeout_keeps_private_record_and_never_resubmits(self):
        steam.remember_option(OPT)
        events = self.controller(["test", 2] + ["test"] * 100)
        now = [0.0]
        with mock.patch.object(steam.time, "monotonic", side_effect=lambda: now[0]), \
             mock.patch.object(steam.time, "sleep", side_effect=lambda seconds: now.__setitem__(0, now[0] + seconds)):
            with self.assertRaisesRegex(RuntimeError, "did not confirm"):
                steam.restore_option(SESSION)
        self.assertEqual(now[0], 20)
        self.assertEqual(events.count("restore"), 1)
        self.assertEqual(steam.option_record().read_text(), OPT)
        self.assertEqual(steam.option_record().stat().st_mode & 0o777, 0o600)

    def test_session_change_after_transient_error_prevents_retry_and_mutation(self):
        steam.remember_option(OPT)
        events = self.controller([2], dict(SESSION, id=43))
        with mock.patch.object(steam.time, "sleep"):
            with self.assertRaisesRegex(RuntimeError, "session changed"):
                steam.restore_option(SESSION)
        self.assertEqual(events, ["read", "state"])
        self.assertEqual(steam.option_record().read_text(), OPT)

    def test_new_focus_during_preflight_prevents_any_write(self):
        events = self.controller([2], dict(SESSION, focus={"focusableApps": [999]}))
        with mock.patch.object(steam.time, "sleep"):
            with self.assertRaisesRegex(RuntimeError, "Another application"):
                steam.read_client(SESSION, OPT, idle=True)
        self.assertEqual(events, ["read", "state"])
        self.assertFalse(steam.option_record().exists())

    def test_option_changed_between_read_and_restore_keeps_record(self):
        steam.remember_option(OPT)
        events = self.controller(["test", False])
        with self.assertRaisesRegex(RuntimeError, "changed outside"):
            steam.restore_option(SESSION)
        self.assertEqual(events, ["read", "restore"])
        self.assertEqual(steam.option_record().read_text(), OPT)

    def test_unknown_write_result_cannot_be_confirmed_in_a_different_session(self):
        steam.remember_option(OPT)
        events = self.controller(["test", 2], dict(SESSION, id=43))
        with self.assertRaisesRegex(RuntimeError, "session changed"):
            steam.restore_option(SESSION)
        self.assertEqual(events, ["read", "restore", "state"])
        self.assertEqual(steam.option_record().read_text(), OPT)

    def test_hard_error_is_not_retried_or_logged_with_private_data(self):
        steam.remember_option(OPT)
        events = self.controller([1])
        with self.assertRaisesRegex(RuntimeError, r"^droiddeckctl cdp failed \(1\)$"):
            steam.restore_option(SESSION)
        self.assertEqual(events, ["read"])
        self.assertEqual(steam.option_record().read_text(), OPT)

    def test_report_reads_only_requested_round_and_filters_output(self):
        def native(code, timeout):
            self.assertIn(timeout, (35, 50))
            return subprocess.check_output([sys.executable, "-I", "-c", code], text=True).strip()

        (self.root / "run.log").write_text("unrelated data\nreturned 0x2a\n")
        with mock.patch.object(steam, "native", side_effect=native):
            for marker in ("done", "done.2"):
                (self.root / marker).write_text("exit=0\n")
            for index, marker in [(2, "done.2"), (None, "done")]:
                self.assertEqual(steam.report(str(self.root), False, index), "returned 0x2a\nexit=0")
                self.assertFalse((self.root / marker).exists())

    def test_pacing_and_eight_target_pso_are_not_cut_at_the_default_line_size(self):
        def native(code, timeout):
            return subprocess.check_output([sys.executable, "-I", "-c", code], text=True).strip()

        pacing = "compat pacing11 count=122 us=" + str([16100] * 120)
        display = ("compat display12 count=122 n=120 graphics_cpu_us=23000 gpu_wait_us=0 dropped=0 us="
                   + str([8333] * 120))
        words = ["ffffffff"] * (45 + 7 * 11)
        words[7], words[34] = "1", "8"
        lines = pacing + "\n" + display + "\ncompat pso12-v4 " + " ".join(words)
        lines += "\nVulkan display sync=fence_fd\nVulkan upscale=fsr1 input=1280x720 output=3040x1904"
        lines += "\ntier2_thread frame=122 tid=1 n1=333 n2=444 disk=111"
        lines += "\ncompat gpu frame=1 " + "passes=1 " * 42 + "submits=1"
        (self.root / "run.log").write_text(lines + "\n")
        (self.root / "done").write_text("exit=0\n")
        with mock.patch.object(steam, "native", side_effect=native):
            self.assertEqual(steam.report(str(self.root), False), lines + "\nexit=0")

    def test_long_report_survives_channel_limit_without_unfiltered_lines(self):
        def native(code, timeout=50):
            data = subprocess.check_output([sys.executable, "-I", "-c", code])
            self.assertLess(len(data), 256 * 1024)
            return data.decode().strip()

        with mock.patch.object(steam, "native", side_effect=native):
            for body in ["compat data=á" * 20, None]:
                lines = [body or "compat " + os.urandom(144).hex() for _ in range(1300)]
                lines.extend(["stopped: texture state", "guest stack [1234]"])
                (self.root / "run.log").write_text("ignored\n" + "\n".join(lines))
                (self.root / "done").write_text("exit=1")
                result = steam.report(str(self.root), False)
                self.assertEqual(result.splitlines(), lines + ["exit=1"])
                self.assertEqual(list(self.root.glob("report-*")), [])

    def test_overflow_keeps_utf8_boundaries_and_failure_at_end(self):
        def native(code, timeout):
            return subprocess.check_output([sys.executable, "-I", "-c", code], text=True).strip()

        with mock.patch.object(steam, "native", side_effect=native), mock.patch.object(steam, "REPORT_LIMIT", 4096):
            (self.root / "done").write_text("exit=1")
            (self.root / "run.log").write_text("compat start\n" + ("compat " + "¥" * 200 + "\n") * 90 + "stopped: fault")
            result = steam.report(str(self.root), False)
            self.assertTrue(result.startswith("compat start\n"))
            self.assertIn("[Black] report omitted middle lines", result)
            self.assertTrue(result.endswith("stopped: fault\nexit=1"))

    def test_rejects_truncated_compressed_report_and_bad_path(self):
        import zlib
        import base64
        data = zlib.compress(b"test" * 512)
        for bad in (data[:-1], data + b"trailing"):
            with self.assertRaises(ValueError):
                steam.unpack_report(str(self.root), "black-z1 " + base64.b64encode(bad).decode())
        with self.assertRaises(ValueError):
            steam.unpack_report(str(self.root), "black-file1 ../report-tmp")

    def test_report_keeps_tier2_parallel_and_long_per_thread_counters(self):
        def native(code, timeout):
            return subprocess.check_output([sys.executable, "-I", "-c", code], text=True).strip()

        rows = ["parallel_invocations=5 parallel_peak=4",
                "tier2_route_bug tid=1 from=0x1000 to=0x2000 crossings=1001",
                "compat routepc12 count=120 tid=2" + " pc=0x2000 hits=4 target=cold"*20,
                "compat frame_time count=120 tid=1" + " sample=1234"*40,
                "compat gpu_pass frame=120 submit=0" + " ticks=1234"*35,
                "tier2 guest=1 arm=2 compile_ns=3 executed=4 fallback=5 cuts=[]",
                "compat imports12 count=120 fast=5 dispatcher=1 sleep=0",
                "compat import_calls12 count=120 tid=1 fast=5 dispatcher=1 name=lib.dll!" + "x"*300,
                "compat native_exit12 count=120 tid=1 total=24" + "".join(f" Reason{i}=1" for i in range(24)),
                "compat cpu_ns12 count=120" + "".join(f" t{tid}=123456789012345" for tid in range(120, 136))]
        with mock.patch.object(steam, "native", side_effect=native):
            (self.root / "done").write_text("exit=0")
            (self.root / "run.log").write_text("\n".join(rows))
            self.assertEqual(steam.report(str(self.root), False).splitlines(), rows + ["exit=0"])

    def test_extended_run_keeps_report_timeout_longer_than_guest(self):
        with mock.patch.object(steam, "SECONDS", 590), mock.patch.object(steam, "native", return_value="exit=0") as native:
            steam.report(str(self.root), False)
        self.assertIn("deadline=time.monotonic()+595", native.call_args.args[0])
        self.assertEqual(native.call_args.kwargs["timeout"], 600)

    def test_long_runs_read_report_once_and_bound_each_native_wait(self):
        for responses, limits in [
            (["finished", "exit=0"], [600, 10]),
            (["pending", "pending", "pending", "exit=124"], [600, 600, 600, 25]),
        ]:
            with mock.patch.object(steam, "SECONDS", 1800), mock.patch.object(steam, "native", side_effect=responses) as call:
                self.assertEqual(steam.report(str(self.root), False), responses[-1])
            self.assertEqual([c.kwargs["timeout"] for c in call.call_args_list], limits)
            self.assertEqual(sum("os.unlink(ready)" in c.args[0] for c in call.call_args_list), 1)
        with mock.patch.object(steam, "SECONDS", 900), mock.patch.object(steam, "native", return_value=""):
            with self.assertRaisesRegex(RuntimeError, "wait response"):
                steam.report(str(self.root), True)

    def test_shader_capture_private_exact_and_repeatable(self):
        def native(code):
            return subprocess.check_output([sys.executable, "-I", "-c", code], text=True).strip()

        def container(size):
            return b"DXBC" + bytes(20) + size.to_bytes(4, "little") + bytes(size - 28)

        pair = container(10000) + container(14576)
        path = self.root / "rejected.pair"
        with mock.patch.object(steam, "native", side_effect=native):
            self.assertIsNone(steam.fetch_shaders(str(self.root)))
            path.write_bytes(pair)
            saved = steam.fetch_shaders(str(self.root))
            self.assertEqual(saved, steam.fetch_shaders(str(self.root)))
            self.assertEqual(saved.parent, Path(".local/shader-pairs"))
            self.assertEqual((self.root / saved).read_bytes(), pair)
            self.assertEqual((self.root / saved).stat().st_mode & 0o777, 0o600)
            for bad in (pair + b"junk", pair[:-1], bytes(64)):
                path.write_bytes(bad)
                with self.assertRaises(ValueError):
                    steam.fetch_shaders(str(self.root))
            self.assertEqual(len(list((self.root / saved.parent).iterdir())), 1)

    def test_single_shader_capture_requires_exactly_one_private_container(self):
        def native(code):
            return subprocess.check_output([sys.executable, "-I", "-c", code], text=True).strip()

        blob = b"DXBC" + bytes(20) + (13000).to_bytes(4, "little") + bytes(12972)
        path = self.root / "rejected.dxbc"
        with mock.patch.object(steam, "native", side_effect=native):
            self.assertIsNone(steam.fetch_shaders(str(self.root), single=True))
            path.write_bytes(blob)
            saved = steam.fetch_shaders(str(self.root), single=True)
            self.assertEqual(saved.parent, Path(".local/shaders11"))
            self.assertEqual(saved.suffix, ".dxbc")
            self.assertEqual((self.root / saved).read_bytes(), blob)
            self.assertEqual((self.root / saved).stat().st_mode & 0o777, 0o600)
            self.assertIsNone(steam.fetch_shaders(str(self.root)))
            for bad in (blob + blob, blob[:-1], bytes(13000)):
                path.write_bytes(bad)
                with self.assertRaises(ValueError):
                    steam.fetch_shaders(str(self.root), single=True)

    def test_batch_capture_validates_all_containers_before_saving(self):
        def native(code):
            return subprocess.check_output([sys.executable, "-I", "-c", code], text=True,
                                           stderr=subprocess.PIPE).strip()

        def shader(size):
            return b"DXBC" + bytes(20) + size.to_bytes(4, "little") + bytes(size - 28)

        first, second = shader(13000), shader(515)
        path = self.root / "rejected.batch"
        with mock.patch.object(steam, "native", side_effect=native):
            self.assertEqual(steam.fetch_shader_batch(str(self.root)), [])
            for data in (first + second[:-1], first + bytes(32), first + b"x", second * 17, shader(131073)):
                path.write_bytes(data)
                with self.assertRaises((ValueError, subprocess.CalledProcessError)):
                    steam.fetch_shader_batch(str(self.root))
                self.assertFalse((self.root / ".local/shaders11").exists())
            path.write_bytes(first + second + first)
            saved = steam.fetch_shader_batch(str(self.root))
            self.assertEqual(len(saved), 2)
            for file, blob in zip(saved, [first, second]):
                self.assertEqual(file.parent, Path(".local/shaders11"))
                self.assertEqual(file.suffix, ".dxbc")
                self.assertEqual((self.root / file).read_bytes(), blob)
                self.assertEqual((self.root / file).stat().st_mode & 0o777, 0o600)

    @staticmethod
    def diagnostic_shader(stage, mask, pad=4):
        import struct

        code = struct.pack("<II4sIII", stage << 16 | 0x60, 7 + pad // 4, b"DXIL",
                           0x100, 16, 4 + pad) + b"BC\xc0\xde" + bytes(pad)
        return (b"DXBC" + bytes(16) + struct.pack("<7I", 1, 88 + len(code), 4, 48, 64, 72, 80)
                + struct.pack("<4sIQ4sI4sI4sI", b"SFI0", 8, mask, b"ISG1", 0, b"OSG1", 0,
                              b"DXIL", len(code)) + code)

    def test_diagnostics12_verified_snapshot_uses_its_private_repository(self):
        import hashlib

        shared = self.root / ".local"
        shared.mkdir(mode=0o700)
        snapshot = self.root / "target" / "verify-a5_b234z"
        snapshot.mkdir(mode=0o700, parents=True)
        local = snapshot / ".local"
        local.symlink_to(shared, target_is_directory=True)
        samples = [self.diagnostic_shader((0, 1, 5)[i % 3], i + 1, 6248 if i < 14 else 6280)
                   for i in range(15)]
        payload = b"".join(hashlib.sha256(blob).digest() + blob for blob in samples)
        self.assertEqual(len(payload), 95972)
        self.enterContext(mock.patch.object(steam, "ROOT", snapshot))
        self.enterContext(mock.patch.object(steam, "native_file", return_value=(payload, "")))
        with self.assertRaisesRegex(steam.Diagnostic12Error, "untrusted-root"):
            steam.fetch_diagnostics12(WORK)
        (snapshot / ".verified-tree").write_text("a" * 40 + "\n")
        saved = steam.fetch_diagnostics12(WORK)
        self.assertEqual(len(saved), 15)
        for (_, _, path), blob in zip(saved, samples, strict=True):
            self.assertEqual((self.root / path).read_bytes(), blob)
            self.assertTrue((snapshot / path).samefile(self.root / path))
        shared.chmod(0o755)
        with self.assertRaisesRegex(steam.Diagnostic12Error, "untrusted-root"):
            steam.fetch_diagnostics12(WORK)
        shared.chmod(0o700)
        local.unlink()
        elsewhere = self.root / "elsewhere"
        elsewhere.mkdir(mode=0o700)
        local.symlink_to(elsewhere, target_is_directory=True)
        with self.assertRaisesRegex(steam.Diagnostic12Error, "untrusted-root"):
            steam.fetch_diagnostics12(WORK)
        self.assertFalse((elsewhere / "diagnostics12").exists())

    def test_diagnostics12_errors_distinguish_transfer_integrity_and_metadata_without_guest_text(self):
        import hashlib

        blob = self.diagnostic_shader(0, 1)
        valid = hashlib.sha256(blob).digest() + blob
        bad = self.diagnostic_shader(1, 0)
        for response, reason in [
            (RuntimeError("PRIVATE"), "transfer"), (ValueError("PRIVATE"), "transfer"),
            (None, "missing-batch"),
            ((valid + valid[:-1], ""), "size sample=2"),
            ((valid + bytes(32) + blob, ""), "digest sample=2"),
            ((valid + valid, ""), "duplicate sample=2"),
            ((hashlib.sha256(bad).digest() + bad, ""), "metadata sample=1"),
        ]:
            with mock.patch.object(steam, "native_file", side_effect=[response]), contextlib.redirect_stderr(io.StringIO()) as err:
                steam.report_diagnostics12(WORK)
                self.assertEqual(err.getvalue(), f"DXIL diagnostics unavailable ({reason})\n")

    def test_diagnostics12_keep_bounded_distinct_compute_programs(self):
        import hashlib

        def sample(mask, n):
            blob = self.diagnostic_shader(5, mask, 4 * n)
            if not mask and n == 1:
                blob = blob.replace(b"SFI0", b"HASH")
            return hashlib.sha256(blob).digest() + blob

        for mask in (0, 0x06000000):
            payload = b"".join(sample(mask, i) for i in range(1, 5))
            with mock.patch.object(steam, "native_file", return_value=(payload, "")):
                rows = steam.fetch_diagnostics12(WORK)
                self.assertEqual([(s, m) for s, m, _ in rows], [("cs", mask)] * 4)
                self.assertEqual(len({path for _, _, path in rows}), 4)
            for i in (1, 5):
                with mock.patch.object(steam, "native_file", return_value=(payload + sample(mask, i), "")):
                    with self.assertRaisesRegex(steam.Diagnostic12Error, "duplicate sample=5"):
                        steam.fetch_diagnostics12(WORK)

    def test_diagnostics12_filter_rejects_other_masks_and_keeps_hard_bounds(self):
        import hashlib
        for value in ("", "x", "0x", "-1", "10000000000000000", "1;env", "0x5\n"):
            with mock.patch.dict(os.environ, BLACK_TEST_CS_MASK12=value), self.assertRaises(ValueError):
                steam.compute_mask12()
        with mock.patch.dict(os.environ, BLACK_TEST_CS_MASK12="0x4000"):
            mask = steam.compute_mask12()
        self.assertEqual(mask, 0x4000)

        def entry(i, stage=5, flags=mask):
            blob = self.diagnostic_shader(stage, flags, 4 * i)
            return hashlib.sha256(blob).digest() + blob

        valid = b"".join(entry(i) for i in range(1, 17))
        for payload in (valid + entry(17), entry(1) * 2, entry(1, 0), entry(1, 5, 0x6004000)):
            with mock.patch.object(steam, "native_file", return_value=(payload, "")):
                with self.assertRaises(ValueError):
                    steam.fetch_diagnostics12(str(self.root), mask)
        with mock.patch.object(steam, "native_file", return_value=(valid, "")):
            self.assertEqual(len(steam.fetch_diagnostics12(str(self.root), mask)), 16)
            with self.assertRaises(ValueError):
                steam.fetch_diagnostics12(str(self.root))

    def test_diagnostics12_verify_each_shader_before_saving_private_samples(self):
        import hashlib

        shader = self.diagnostic_shader
        def record(blob):
            return hashlib.sha256(blob).digest() + blob

        def native(code):
            return subprocess.check_output([sys.executable, "-I", "-c", code], text=True,
                                           stderr=subprocess.PIPE).strip()

        batch = self.root / "diagnostics12.batch"
        folder = self.root / ".local/diagnostics12"
        mask = 0x8000000000000040
        samples = [shader(5, mask, 13000), shader(1, mask), shader(0, 1), shader(0, 2),
                   shader(3, 0), shader(4, 0)]
        valid = b"".join(map(record, samples))
        with mock.patch.object(steam, "native", side_effect=native):
            self.assertEqual(steam.fetch_diagnostics12(str(self.root)), [])
            batch.write_bytes(bytes(262145))
            with self.assertRaises(subprocess.CalledProcessError):
                steam.fetch_diagnostics12(str(self.root))
            batch.write_bytes(valid)
            saved = steam.fetch_diagnostics12(str(self.root))
            self.assertEqual(saved, steam.fetch_diagnostics12(str(self.root)))
        self.assertEqual([(s, m) for s, m, _ in saved],
                         [("cs", mask), ("vs", mask), ("ps", 1), ("ps", 2), ("hs", 0), ("ds", 0)])
        self.assertEqual(folder.stat().st_mode & 0o777, 0o700)
        for (_, _, path), blob in zip(saved, samples, strict=True):
            self.assertEqual(path, Path(".local/diagnostics12") / (hashlib.sha256(blob).hexdigest() + ".dxil"))
            self.assertEqual((self.root / path).stat().st_mode & 0o777, 0o600)
            self.assertEqual((self.root / path).read_bytes(), blob)
        self.assertFalse((self.root / ".local/shader-pairs").exists())
        self.assertFalse((self.root / ".local/shaders11").exists())

        folder.rename(self.root / "valid")
        invalid = [valid[:-1], valid + b"x", valid[:-1] + b"!", valid + record(shader(0, 1, 8)),
                   record(shader(0, 0)), record(shader(2, mask)),
                   b"".join(record(shader(1, i + 1)) for i in range(17))]
        for offset in (0, 20, 24, 28, 32, 48, 52, 80, 84, 88, 92, 96, 100, 104, 108, 112):
            bad = bytearray(shader(0, 3))
            bad[offset] ^= 128
            invalid.append(valid + record(bad))
        for payload in invalid:
            with mock.patch.object(steam, "native_file", return_value=(payload, "")):
                with self.assertRaises(ValueError):
                    steam.fetch_diagnostics12(str(self.root))
                self.assertFalse(folder.exists())
        with mock.patch.object(steam, "native_file", return_value=(valid, "")):
            folder.symlink_to(self.root / "valid")
            with self.assertRaises(ValueError):
                steam.fetch_diagnostics12(str(self.root))
            folder.unlink()
            folder.mkdir(mode=0o700)
            folder.chmod(0o755)
            with self.assertRaises(ValueError):
                steam.fetch_diagnostics12(str(self.root))
            self.assertEqual(list(folder.iterdir()), [])

    def test_shader_capture_rejects_corruption_and_truncation(self):
        for response in ("64 " + "0" * 64 + "\nAAAA", "64 " + "0" * 64 + "\n" + "AAAA" * 21 + "AA=="):
            with mock.patch.object(steam, "native", return_value=response):
                with self.assertRaises(ValueError):
                    steam.fetch_shaders(str(self.root))
        self.assertFalse((self.root / ".local/shader-pairs").exists())

    def test_private_frame_transfer_with_skipped_frames(self):
        @contextlib.contextmanager
        def transfer():
            with steam.socket.socket() as server:
                server.bind(("127.0.0.1", 0))
                server.listen(1)
                server.settimeout(5)
                yield server, server.getsockname()[1], "a" * 64

        def native(code, timeout):
            subprocess.run([sys.executable, "-I", "-c", code], timeout=timeout,
                           capture_output=True, check=True)

        self.enterContext(mock.patch.object(steam, "transfer", transfer))
        self.enterContext(mock.patch.object(steam, "native", side_effect=native))
        self.assertIsNone(steam.fetch_frames(str(self.root)))
        self.assertFalse((self.root / ".local/frames").exists())
        expected = {}
        for number in (1, 4, 8, 512, 2048, 6144, 7168, 20480, 24576, 28672, 32768, 49152, 65536):
            pixels = bytes([number % 251, 41, 7]) * (320 * 180)
            (self.root / f"frame-{number}.rgb").write_bytes(pixels)
            expected[f"frame-{number}.ppm"] = b"P6\n320 180\n255\n" + pixels
        saved = self.root / steam.fetch_frames(str(self.root))
        self.assertEqual(saved.parent, self.root / ".local/frames")
        self.assertEqual(saved.stat().st_mode & 0o777, 0o700)
        self.assertEqual({f.name: f.read_bytes() for f in saved.iterdir()}, expected)
        for f in saved.iterdir():
            self.assertEqual(f.stat().st_mode & 0o777, 0o600)
        invalid = self.root / "frame-64.rgb"
        invalid.symlink_to("frame-1.rgb")
        with self.assertRaises(ValueError):
            steam.fetch_frames(str(self.root))
        invalid.unlink()
        invalid.write_bytes(b"short")
        with self.assertRaises(ValueError):
            steam.fetch_frames(str(self.root))
        self.assertEqual(list(saved.parent.iterdir()), [saved])

    def test_frame_transfer_can_use_existing_native_channel(self):
        def native(code):
            return subprocess.check_output([sys.executable, "-I", "-c", code], text=True).strip()

        pixels = os.urandom(100_000) + bytes(320 * 180 * 3 - 100_000)
        (self.root / "frame-64.rgb").write_bytes(pixels)
        with (mock.patch.object(steam, "native", side_effect=native) as run,
              mock.patch.object(steam, "transfer", side_effect=RuntimeError("private response")),
              contextlib.redirect_stderr(io.StringIO()) as log):
            saved = self.root / steam.fetch_frames(str(self.root))
        self.assertEqual(run.call_count, 3)
        self.assertNotIn("private response", log.getvalue())
        self.assertEqual((saved / "frame-64.ppm").read_bytes(), b"P6\n320 180\n255\n" + pixels)

    def test_frame_archive_is_bounded_and_consumed_exactly(self):
        import zlib

        empty = zlib.compress(b"0000")
        for payload in (b"broken", empty[:-1], empty + b"extra", zlib.compress(b"0000x"),
                        zlib.compress(bytes(len(steam.FRAMES) * (320 * 180 * 3 + 33) + 1))):
            with (mock.patch.object(steam, "native"),
                  mock.patch.object(steam, "native_file", return_value=(payload, "")),
                  self.assertRaises(ValueError)):
                steam.packed_frames(str(self.root))

    def test_frame_transfer_rejects_corruption(self):
        for payload in (b"", b"0?", b"0001" + bytes(32 + 320 * 180 * 3), b"001"):
            with self.assertRaises(ValueError):
                steam.read_frames(io.BytesIO(payload))
