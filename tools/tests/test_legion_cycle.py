import contextlib
import importlib.machinery
import importlib.util
import io
import json
import os
from pathlib import Path
import signal
import stat
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
loader = importlib.machinery.SourceFileLoader("legion_cycle", str(Path(__file__).resolve().parents[1] / "legion-cycle"))
cycle = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(cycle)

SERIAL = "test-legion:1234"
RESTORED = "Steam launch options restored\n"


def reply(code=0, out="", err=""):
    return subprocess.CompletedProcess([], code, out, err)


def state(**overrides):
    session = dict(id="original", mode="steam", phase="READY", running=True)
    session.update(overrides)
    return reply(out=json.dumps(dict(ok=True, session=session, private="controller data")))


def prefs(auto_close=False):
    return reply(out=json.dumps(dict(ok=True, values={"returnAfterGame": auto_close})))


def complete():
    return reply(out=RESTORED + "returned 0x2a\nexit=0\n")


class TestCycle(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.owner = self.root / f"droiddeck-{SERIAL}.lock" / "owner"
        self.logs = self.root / ".local/cycles"
        self.calls = []
        self.out = io.StringIO()
        self.err = io.StringIO()
        env = dict(DROIDDECKCTL="fake-ctl", DROIDDECK_PACKAGE="example.package",
                   BLACK_TEST_CRT="user-crt", BLACK_TEST_DISPLAY="1", BLACK_TEST_LOOP="1",
                   BLACK_PROFILE="1", BLACK_TEST_RECOVER="1", BLACK_GAME_ARGS="ignored")
        for patch in (mock.patch.dict(os.environ, env, clear=True),
                      mock.patch.object(cycle, "ROOT", self.root),
                      mock.patch.object(cycle, "LOCK_ROOT", self.root),
                      mock.patch.object(cycle.time, "sleep"),
                      mock.patch.object(cycle.subprocess, "run", side_effect=self.invoke)):
            patch.start()
            self.addCleanup(patch.stop)

    def invoke(self, cmd, **kwargs):
        command = [Path(cmd[0]).name, *cmd[1:]]
        self.calls.append((command, kwargs.get("env")))
        if command[0] != "android-build":
            self.assertTrue(self.owner.read_text().startswith("black-legion-cycle "))
        response = self.replies.pop(0)
        return response() if callable(response) else response

    def execute(self, games, *replies):
        self.calls.clear()
        self.replies = list(replies)
        with contextlib.redirect_stdout(self.out), contextlib.redirect_stderr(self.err):
            result = cycle.main([SERIAL, *games])
        self.assertFalse(self.replies)
        return result

    def test_idle_build_once_and_resume_after_guest_stop(self):
        def build():
            self.assertFalse(self.owner.parent.exists())
            return reply()

        report = (RESTORED + "compat pso12-v1 1 2\ncompat pso12-v1 1 2\ncompat pso12-v1 1 3\n"
                  "elapsed_us=1234567 host_dispatches=33\nphase=entry ip=0xca translated_instructions=1234\n"
                  "stopped: missing call\nexit=1\n")
        pending = state(focus={"focusableApps": [769, 4231820]})
        self.assertEqual(self.execute(
            ["castle", "ghost", "hades"], build, state(phase="IDLE", running=False), state(), prefs(),
            reply(1, report), pending, state(), complete(), state(), complete(), state()), 1)
        ctl = ["fake-ctl", "--serial", SERIAL]
        self.assertEqual([cmd for cmd, _ in self.calls], [
            ["android-build"], ctl + ["state"], ctl + ["start", "steam", "--wait", "--reuse"],
            ctl + ["prefs", "get", "session", "returnAfterGame"],
            ["steam-test", SERIAL, "4231820", "Castlevania Belmont's Curse.exe"],
            ctl + ["state"], ctl + ["state"],
            ["steam-test", SERIAL, "2215430", "GhostOfTsushima.exe"], ctl + ["state"],
            ["steam-test", SERIAL, "1145350", "Ship/Hades2.exe"], ctl + ["state"],
        ])
        for cmd, env in self.calls:
            if not env:
                continue
            for key in ("BLACK_TEST_DISPLAY", "BLACK_PROFILE", "BLACK_TEST_LOOP", "BLACK_TEST_RECOVER"):
                self.assertEqual(env[key], "0")
            if cmd[0] == "steam-test":
                self.assertEqual(env["DROIDDECK_PACKAGE"], "example.package")
                self.assertEqual(env["BLACK_TEST_CRT"], "user-crt")
                self.assertEqual(env["BLACK_GAME_ARGS"], "-nolauncher" if cmd[2] == "2215430" else "")
                self.assertNotEqual(env.get("BLACK_GUEST_DEBUG"), "1")
                for key in ("BLACK_TEST_PREBUILT", "BLACK_EXPERIMENTAL_D3D12", "BLACK_OFFSCREEN", "BLACK_TEST_TRACE"):
                    self.assertEqual(env[key], "1")
        self.assertFalse(self.owner.parent.exists())
        log, = self.logs.glob("*.log")
        self.assertEqual(stat.S_IMODE(log.stat().st_mode), 0o600)
        self.assertIn(report, log.read_text())
        self.assertNotIn("controller data", log.read_text())
        self.assertIn("black_ms=1234.567 instructions=1234 pso12_unique=2 stopped: missing call", self.out.getvalue())
        self.assertIn("tools/check-pipeline12 ", self.out.getvalue())

    def test_mrt_summary_deduplicates_by_complete_record(self):
        fields = ["ffffffff"] * (45 + 7 * 11)
        fields[7], fields[34], fields[-1] = "1", "8", "f"
        line = "compat pso12-v4 " + " ".join(fields)
        old = "compat pso12-v3 " + " ".join(fields[:45])
        report = "\n".join([old, line, line, line[:-1] + "7"])
        result, replay = cycle.summary("ghost", report, 1.0)
        self.assertTrue(replay)
        self.assertIn("pso12_unique=3 ", result)

    def test_coverage_hint_uses_only_an_address_inside_the_main_pe(self):
        def trace(ip):
            return (f"phase=entry ip={ip} translated_instructions=38 imports_called=2\n"
                    "stopped: unsupported: shl edx,cl\n")
        path = self.root / ".local/ghost.exe"
        path.parent.mkdir(exist_ok=True)
        output = trace("0x140001321")
        self.assertIsNone(cycle.coverage_hint("ghost", output))
        pe = bytearray(64 + 84)
        pe[:2] = b"MZ"
        pe[60] = 64
        pe[64:70] = b"PE\0\0\x64\x86"
        pe[88:90] = b"\x0b\x02"
        pe[112:120] = (0x140000000).to_bytes(8, "little")
        pe[144:148] = (0x2000).to_bytes(4, "little")
        path.write_bytes(pe)
        self.assertEqual(cycle.coverage_hint("ghost", output),
                         "tools/check-coverage .local/ghost.exe --at 0x140001321")
        for bad in ("0x140002000", "0x13fffffff", "0x180001321", "0x140001321; echo"):
            self.assertIsNone(cycle.coverage_hint("ghost", trace(bad)))
        self.assertIsNone(cycle.coverage_hint("ghost", output.replace("unsupported:", "import")))
        caller = "stopped: import shlwapi.dll!PathCombineA from 0x140001321\n"
        self.assertEqual(cycle.coverage_hint("ghost", caller),
                         "tools/check-coverage .local/ghost.exe --at 0x140001321")
        for bad in (caller.strip() + " extra", caller.replace("14000", "18000"), caller.replace("A ", "A; ")):
            self.assertIsNone(cycle.coverage_hint("ghost", bad))
        worker = trace("0x18180bac5").replace(
            "stopped:", "compat instruction site=mixer.dll+0x1234 function=0x1200\n"
                        "compat worker tid=15 parent=3\nstopped:")
        self.assertIsNone(cycle.coverage_hint("ghost", worker))
        pe[112:120] = (0x180000000).to_bytes(8, "little")
        (path.parent / "mixer.dll").write_bytes(pe)
        self.assertEqual(cycle.coverage_hint("ghost", worker),
                         "tools/check-coverage .local/mixer.dll --at 0x180001234")
        for bad in ("../mixer.dll", "mixer.dll; echo", "/mixer.dll"):
            self.assertIsNone(cycle.coverage_hint("ghost", worker.replace("mixer.dll", bad)))
        self.assertIsNone(cycle.coverage_hint("ghost", worker.replace("0x1234", "0x2000")))
        path.write_bytes(pe[:-1])
        self.assertIsNone(cycle.coverage_hint("ghost", output))

    def test_only_exact_private_shader_commands_are_forwarded(self):
        digest = "e" * 64
        good = f"tools/check-embedded-shaders --shader11 .local/shaders11/{digest}.dxbc"
        pair = f"tools/check-embedded-shaders --pair12 .local/shader-pairs/{digest}.pair"
        report = f"{RESTORED}{good}\n{good} extra\n{pair}\n{good[:-1]}\nstopped: DXBC\nexit=1\n"
        self.assertEqual(self.execute(["castle"], reply(), state(), reply(1, report), state()), 1)
        self.assertEqual([s for s in self.out.getvalue().splitlines() if s.startswith("tools/")], [good, pair])

    def test_display_verification_precedes_steam(self):
        self.assertEqual(self.execute(["hades", "--display"], reply(), reply(1)), 2)
        self.assertEqual([c for c, _ in self.calls], [["android-build"], ["steam-test", "--verify-display", SERIAL]])
        self.assertFalse(self.owner.parent.exists())
        self.assertIn("Installed DroidDeck Black", self.err.getvalue())

    def test_display_launch_uses_lab_variant_and_matching_apk(self):
        report = RESTORED + "stopped: dispatch limit\nexit=1\n"
        self.assertEqual(self.execute(["hades", "--display"], reply(), reply(), state(), reply(1, report), state()), 1)
        for command, env in self.calls:
            if command[0] in ("android-build", "steam-test"):
                self.assertEqual(env["BLACK_TEST_DISPLAY"], "1")
                self.assertEqual(env["BLACK_PROBE_D3D12"], "1")
                self.assertEqual(env["BLACK_TEST_FOREGROUND"], "1")
                self.assertEqual(env["BLACK_OFFSCREEN"], "0")
        self.assertFalse(self.owner.parent.exists())

    def test_frame_directory_requires_exact_private_path(self):
        valid = "frames saved .local/frames/123-abc12d3_"
        report = f"{RESTORED}{valid}\n{valid}/secret\nframes saved .local/frames/../tokens\nexit=0\n"
        self.assertEqual(self.execute(["hades"], reply(), state(), reply(0, report), state()), 0)
        self.assertEqual([line for line in self.out.getvalue().splitlines() if line.startswith("frames")], [valid])

    def test_cycle_reports_only_observed_cache_and_presentation_counters(self):
        out = ("elapsed_us=12 host_dispatches=42 compiled_blocks=38 linked=true\n"
               "profile cache compiled=38 evictions=10 recompiled=8 changed=1 sites=29 dropped=1 active_bytes=32768\n"
               "compat present d3d12 count=16\ncompat present d3d12 count=2\n"
               "compat present d3d11 count=99 private\ncompat present d3d12 count=999999999999999999999\n")
        report, _ = cycle.summary("ghost", out, 400)
        self.assertIn("compiled=38 recompiled_min=8 jit_active_bytes=32768 d3d12_presents_min=16 ", report)
        self.assertNotIn("private", report)
        self.assertNotIn("d3d11", report)
        self.assertEqual(cycle.translation_metrics("stopped: no data\n"), "")

    def test_extended_timeout_waits_for_idle_and_skips_next_game(self):
        commands = ["hades", "ghost", "--seconds", "1200", "--wait-idle"]
        self.assertEqual(self.execute(commands, reply(), state(), prefs(), reply(2, RESTORED + "exit=124\n"),
                                      state(phase="IDLE", running=False)), 2)
        self.assertEqual(self.calls[3][1]["BLACK_TEST_SECONDS"], "1200")
        self.assertEqual(self.calls[-1][0][-4:], ["wait", "idle", "--timeout", "25"])
        self.assertIn("1200s timeout", self.out.getvalue())
        self.assertIn("DroidDeck IDLE", self.out.getvalue())
        self.assertFalse(self.owner.parent.exists())

    def test_bench_restricts_game_and_deadline_before_build(self):
        for args in (["ghost", "--bench"], ["hades", "castle", "--bench"],
                     ["hades", "--bench", "--game-args", "hades=foo"], ["hades", "--recording", "test"]):
            with self.assertRaises(SystemExit):
                self.execute(args)
            self.assertFalse(self.calls)
        self.assertEqual(self.execute(["hades", "--bench", "--seconds", "90"]), 2)
        self.assertFalse(self.calls)

    def test_bench_passes_counters_and_prints_validated_route(self):
        line = "bench startup_ms=1.000 route_ms=45000.000 fps=25.000"
        self.assertEqual(self.execute(["hades", "--bench", "--game-args", "hades=/MSAA=false"], reply(), state(),
                                      reply(out=RESTORED + line + "\nreturned 0x0\nexit=0\n"), state()), 0)
        cmd, env = self.calls[2]
        self.assertEqual(cmd[-1], "--bench")
        self.assertEqual(env["BLACK_GAME_ARGS"], "/MSAA=false")
        self.assertEqual(env["BLACK_TEST_SECONDS"], "600")
        self.assertEqual(env["BLACK_TEST_BENCH_SHA256"], cycle.bench.digest(cycle.bench.read()))
        for flag in ("BLACK_LOAD_STATS", "BLACK_LOAD_THREADS", "BLACK_TIER2_STATS"):
            self.assertEqual(env[flag], "1")
        self.assertIn("bench_source=proposed", self.out.getvalue())
        self.assertIn("scene_unverified=1", self.out.getvalue())
        self.assertIn(line, self.out.getvalue())

    def test_staged_install_pins_cli_and_apk_under_one_device_lock(self):
        commit = "a" * 40
        stage = self.root / ".local/stage"
        stage.mkdir(parents=True)
        os.environ["ANDROID_HOME"] = "sdk"
        args = ["hades", "--install-staged"]
        sha = reply(out=commit + "\n")
        self.assertEqual(self.execute(args, sha), 2)
        for name in (f"DroidDeck-Black-{commit}.apk", f"black-android-arm64-{commit}",
                     f"black-android-arm64-{commit}.sig"):
            (stage / name).write_bytes(b"fixture")
        self.assertEqual(self.execute(args, sha, reply(), reply(1)), 2)
        self.assertEqual([c[0] for c, _ in self.calls], ["git", "apksigner", "java"])
        self.assertEqual(self.execute(args, sha, reply(), reply(), reply(), reply(1)), 2)
        self.assertEqual(self.calls[3][0], ["adb", "-s", SERIAL, "install", "-r",
                                           stage / f"DroidDeck-Black-{commit}.apk"])
        self.assertEqual(self.calls[4][0], ["steam-test", "--verify-display", SERIAL])
        self.assertEqual(self.calls[4][1]["BLACK_TEST_STAGE"], commit)
        self.assertFalse(self.owner.exists())

    def test_staged_revision_must_be_an_exact_hash(self):
        os.environ["BLACK_TEST_REVISION"] = "--help"
        self.assertEqual(self.execute(["hades", "--install-staged"]), 2)
        self.assertEqual(self.calls, [])

    def test_bad_time_limit_stops_before_build(self):
        for seconds in ("0", "-2", "1801"):
            self.assertEqual(self.execute(["hades", "--seconds", seconds]), 2)
            self.assertFalse(self.calls)

    def test_processor_override_is_scoped_to_one_game(self):
        with mock.patch.dict(os.environ, BLACK_PROCESSORS="4"):
            self.assertEqual(self.execute(
                ["hades", "castle", "--processors", "hades=2"],
                reply(), state(), prefs(), complete(), state(), complete(), state()), 0)
        limits = [env.get("BLACK_PROCESSORS") for cmd, env in self.calls if cmd[0] == "steam-test"]
        self.assertEqual(limits, ["2", "4"])
        for args in (["hades=2", "--processors", "hades=3"], ["ghost=5"], ["hades=65"], ["hades=0"]):
            with self.assertRaises(SystemExit):
                self.execute(["hades", "--processors", *args])
            self.assertFalse(self.calls)

    def test_load_report_only_sums_complete_windows(self):
        row = "compat load ms=100 blocks=10 interval=5 active=2 top=2=4,1=1 switches=2 reads=1 bytes=21\n"
        output = row * 2 + row.replace("top=2=4", "top=private") + row[:-3]
        self.assertEqual(cycle.translation_metrics(output), "switches=4 reads=2 read_bytes=42 ")

    def test_present11_count_excludes_malformed_intervals_and_frame_markers(self):
        row = "compat load_present11 blocks=142 present11=5 publish11_us=272\n"
        output = row * 2 + "compat frame11 count=5 elapsed_us=600 publish_us=84\n"
        output += row[:-1] + " bad\n" + row.replace("present11=5", "present11=-1") + row[:-5]
        self.assertEqual(cycle.translation_metrics(output), "present11=10 publish11_us=544 ")

    def test_runtime_sums_complete_windows_and_omits_partial_cpu_time(self):
        row = ("compat load_runtime blocks=300 wall_us=180 cpu_us=124 sleep_us=30 "
               "host=32 imports=10 flushes=8 full=1\n")
        malformed = row.replace("host=32", "host=private") + row[:-1] + " bad\n" + row[:-5]
        self.assertEqual(cycle.translation_metrics(row * 2 + malformed),
                         "wall_us=360 cpu_us=248 sleep_us=60 host=64 imports=20 flushes=16 full_flushes=2 ")
        self.assertEqual(cycle.translation_metrics(row + row.replace("cpu_us=124", "cpu_us=-1")),
                         "wall_us=360 sleep_us=60 host=64 imports=20 flushes=16 full_flushes=2 ")

    def test_schedule_report_rejects_partial_or_untrusted_counters(self):
        row = ("compat load_schedule blocks=42 dispatch=1 pause=2 yield=0 wait=3 exit=0 "
               "lt64=2 present12=5 publish_us=112\n")
        output = row * 2 + row[:-1] + " bad\n" + row.replace("pause=2", "pause=-2") + row[:-8]
        self.assertEqual(cycle.translation_metrics(output),
                         "dispatch=2 pause=4 wait=6 lt64=4 present12=10 publish_us=224 ")

    def test_bad_processor_limit_stops_before_build_or_steam(self):
        for value in ("0", "-1", "65", "02", "64;exit", ""):
            with mock.patch.dict(os.environ, BLACK_PROCESSORS=value):
                self.assertEqual(self.execute(["hades"]), 2)
                self.assertFalse(self.calls)
                self.assertFalse(self.owner.parent.exists())

    def test_bad_budget_stops_before_build_or_steam(self):
        for value in ["-1", "0", "01", "1 2", "1" * 20]:
            with mock.patch.dict(os.environ, BLACK_MAX_BLOCKS=value):
                self.assertEqual(self.execute(["hades"]), 2)
                self.assertFalse(self.calls)
                self.assertFalse(self.owner.parent.exists())

    def test_summary_restricts_exception_detail_to_type_and_last_interface(self):
        output = ("compat D3D12 QueryInterface iid_le=0123456789abcdef0123456789abcdef status=0x0\n"
                  "compat D3D12 GetDevice iid_le=0123456789abcdef0123456789abcdef status=0x80004002\n"
                  "compat C++ exception type=.?AVFailure@@\n"
                  "compat C++ exception type=.private value\n"
                  "compat D3D12 QueryInterface iid_le=private status=0x0\n"
                  "stopped: guest exception 0xe06d7363 at 0x4000\n")
        report, replay = cycle.summary("ghost", output, 400)
        self.assertFalse(replay)
        self.assertIn("C++ exception type=.?AVFailure@@", report)
        self.assertIn("GetDevice iid_le=", report)
        self.assertNotIn("QueryInterface", report)
        self.assertNotIn("private", report)

    def test_summary_isolates_last_memory_fault_site(self):
        output = ("compat fault site=old.dll+0x1000 tid=2 depth=0\n"
                  "guest debug private detail\n"
                  "compat fault site=test.dll+0x1060 function=0x1020 tid=15 depth=1\n"
                  "stopped: memory access 0x8\n")
        report, replay = cycle.summary("ghost", output, 1400)
        self.assertFalse(replay)
        self.assertIn("memory access 0x8 | fault site=test.dll+0x1060 function=0x1020 tid=15 depth=1", report)
        self.assertNotIn("private", report)
        self.assertNotIn("old.dll", report)

    def test_summary_keeps_shader_failure_separate_from_guest_exception(self):
        output = ("elapsed_us=1234500\ncompat CreateComputePipelineState rejected: earlier\n"
                  "compat CreateGraphicsPipelineState rejected: vertex shader: unsupported DXIL block 16\n"
                  "guest debug private detail\nstopped: guest exception 0xe06d7363\n")
        report, replay = cycle.summary("hades", output, 1800)
        self.assertFalse(replay)
        self.assertIn("launcher_ms=565.500 black_ms=1234.500", report)
        self.assertIn("stopped: guest exception 0xe06d7363 | CreateGraphicsPipelineState rejected:", report)
        self.assertIn("vertex shader: unsupported DXIL block 16", report)
        self.assertNotIn("private detail", report)
        self.assertNotIn("earlier", report)

    def test_waits_without_starting_or_configuring_active_session(self):
        for _ in range(2):
            self.assertEqual(self.execute(["ghost"], reply(), state(phase="STARTING_STEAM"),
                                          state(), complete(), state()), 0)
            self.assertEqual(self.calls[2][0], ["fake-ctl", "--serial", SERIAL, "wait", "ready"])
        self.assertEqual(len(list(self.logs.glob("*.log"))), 2)

    def test_default_return_after_game_waits_for_idle_before_restarting(self):
        for enabled in (True, None):
            idle = state(phase="IDLE", running=False)
            self.assertEqual(self.execute(["ghost","castle"], reply(), state(), prefs(enabled),
                             complete(), idle, idle, state(id="second"), complete(), state(id="second")),0)
            self.assertEqual(self.calls[4][0][-4:], ["wait","idle","--timeout","22"])
            self.assertEqual(self.calls[6][0][-4:], ["start","steam","--wait","--reuse"])

    def test_reuses_only_a_confirmed_unchanged_steam_menu_after_idle_timeout(self):
        timeout = reply(5, json.dumps({"ok": False, "error": {"code": "TIMEOUT"}}))
        menu = dict(focusableApps=[769])
        sequence = (reply(), state(), prefs(True), complete(), timeout)
        self.assertEqual(self.execute(["ghost", "castle"], *sequence,
                                      state(focus=menu), complete(), state()), 0)
        self.assertEqual(sum(c[0][0] == "steam-test" for c in self.calls), 2)
        self.assertFalse(any("start" in cmd or "stop" in cmd for cmd, _ in self.calls))
        for pending in [state(), state(id="new", focus=menu), state(phase="STOPPING"),
                        state(focus=dict(focusableApps=[769, 123])), state(focus=menu, running=False)]:
            with self.subTest(pending=pending):
                self.assertEqual(self.execute(["ghost", "castle"], *sequence, pending), 2)
                self.assertEqual(sum(c[0][0] == "steam-test" for c in self.calls), 1)
        failure = reply(5, json.dumps({"ok": False, "error": {"code": "ARTIFACT_TIMEOUT"}}))
        self.assertEqual(self.execute(["ghost", "castle"], *sequence[:-1], failure), 2)

    def test_fails_closed_on_controller_or_session_failure(self):
        for problem in (reply(1), reply(out="broken"), reply(out='{"ok":false}'),
                        state(mode="desktop"), state(phase="FAILED"), state(phase="SUSPENDED"),
                        state(focus={"focusableApps": [789]})):
            with self.subTest(reply=problem):
                self.assertEqual(self.execute(["hades"], reply(), problem), 2)
                self.assertFalse(self.owner.parent.exists())
        self.assertEqual(self.execute(["ghost"], reply(), state(phase="STARTING_STEAM"), state(id="other")), 2)
        self.assertEqual(self.execute(["castle", "hades"], reply(), state(), prefs(), complete(), state(id="other")), 2)

    def test_no_next_game_without_confirmed_exit_and_restoration(self):
        for failure in (reply(1, "exit=1\n"), reply(0, "exit=0\n"), reply(1, RESTORED),
                        reply(1, RESTORED + "exit=0\n"), reply(2, RESTORED + "exit=2\n"),
                        reply(1, RESTORED + "exit=1\n", "Traceback (most recent call last):")):
            with self.subTest(failure=failure):
                self.assertEqual(self.execute(["castle", "ghost"], reply(), state(), prefs(), failure), 2)
                self.assertFalse(self.owner.parent.exists())

    def test_preflight_uses_same_lock_and_stops_before_launch_on_failure(self):
        games = ["castle", "--preflight", "exception4,exception4-bad", "--wait-idle", "--profile"]
        self.assertEqual(self.execute(games, reply(), reply(), reply(1)), 2)
        self.assertEqual([c for c, _ in self.calls], [
            ["android-build"], ["android-unit", SERIAL],
            ["android-probes", SERIAL, "--reuse-pe", "exception4", "exception4-bad"],
        ])
        self.assertFalse(self.owner.parent.exists())
        self.assertEqual(self.execute(games, reply(), reply(), reply(), state(), complete(),
                                      state(phase="IDLE", running=False)), 0)
        self.assertFalse(any(k.startswith("BLACK_") for k in self.calls[2][1]))
        self.assertEqual(self.calls[-2][1]["BLACK_PROFILE"], "1")
        self.assertEqual(self.calls[-1][0][-4:], ["wait", "idle", "--timeout", "25"])
        self.assertIn("DroidDeck IDLE", self.out.getvalue())
        self.assertFalse(self.owner.parent.exists())

    def test_final_state_must_confirm_idle_when_requested(self):
        self.assertEqual(self.execute(["ghost", "--wait-idle"], reply(), state(), complete(), state()), 2)
        self.assertNotIn("DroidDeck IDLE", self.out.getvalue())
        self.assertFalse(self.owner.parent.exists())

    def test_diagnostic_shader_batch_marks_each_api(self):
        with mock.patch.dict(os.environ, BLACK_TEST_SHADER_BATCH="1"):
            self.assertEqual(self.execute(
                ["castle", "ghost", "hades"], reply(), state(), prefs(),
                complete(), state(), complete(), state(), complete(), state()), 0)
        runs = [env.get("BLACK_TEST_SHADER_BATCH") for cmd, env in self.calls if cmd[0] == "steam-test"]
        self.assertEqual(runs, ["1", "1", "1"])
        self.assertEqual(self.out.getvalue().count("diagnostic_shader11 "), 1)
        self.assertIn("diagnostic_shader11 castle", self.out.getvalue())
        self.assertIn("diagnostic_shader12 ghost", self.out.getvalue())
        self.assertIn("diagnostic_shader12 hades", self.out.getvalue())

    def test_extra_arguments_are_explicit_and_scoped_to_the_selected_game(self):
        self.assertEqual(self.execute(
            ["ghost", "hades", "--game-args", "hades=/MSAA=false", "--game-args", "ghost=-test 1"],
            reply(), state(), prefs(), complete(), state(), complete(), state()), 0)
        launches = [env["BLACK_GAME_ARGS"] for cmd, env in self.calls if cmd[0] == "steam-test"]
        self.assertEqual(launches, ["-nolauncher -test 1", "/MSAA=false"])
        self.assertNotIn("/MSAA=false", self.out.getvalue())
        for item in ("ghost=/MSAA=false", "hades=bad\ncmd", "hades="):
            with self.assertRaises(SystemExit):
                self.execute(["hades", "--game-args", item])
            self.assertFalse(self.calls)

    def test_build_failure_does_not_touch_device(self):
        self.assertEqual(self.execute(["castle"], reply(1)), 2)
        self.assertFalse(self.owner.parent.exists())

    def test_never_removes_a_foreign_lock(self):
        self.owner.parent.mkdir()
        self.owner.write_text("other")
        self.assertEqual(self.execute(["castle"], reply()), 2)
        self.assertEqual(self.owner.read_text(), "other")
        self.owner.unlink()
        self.owner.parent.rmdir()

        def changed():
            self.owner.write_text("different")
            return complete()

        self.assertEqual(self.execute(["castle", "ghost"], reply(), state(), prefs(), changed), 2)
        self.assertEqual(self.owner.read_text(), "different")

    def test_interrupt_waits_for_report_and_restore(self):
        def interrupt():
            signal.getsignal(signal.SIGINT)(signal.SIGINT, None)
            self.assertTrue(self.owner.exists())
            return complete()

        self.assertEqual(self.execute(["hades", "ghost"], reply(), state(), prefs(), interrupt), 130)
        log, = self.logs.glob("*.log")
        self.assertIn(RESTORED, log.read_text())
        self.assertFalse(self.owner.parent.exists())


if __name__ == "__main__":
    unittest.main()
