from pathlib import Path
import runpy
import subprocess
import tempfile
import unittest
from unittest import mock

TOOLS = Path(__file__).resolve().parents[1]
EMU = runpy.run_path(str(TOOLS / "android-emulator"))
STRESS = runpy.run_path(str(TOOLS / "android-thread-stress"))


class Emulator(unittest.TestCase):
    def test_stress_forwards_eager_but_rejects_invalid_tier(self):
        self.assertIn("export BLACK_TIER2=eager", STRESS["script"]("/tmp", "eager"))
        with self.assertRaises(ValueError):
            STRESS["script"]("/tmp", "64;exit")

    def setUp(self):
        self.tmp = Path(self.enterContext(tempfile.TemporaryDirectory()))
        namespace = EMU["manage"].__globals__
        self.enterContext(mock.patch.dict(namespace, LOG=self.tmp / "avd.log", SDK=self.tmp))
        self.output = self.enterContext(mock.patch.object(subprocess, "check_output"))
        self.run = self.enterContext(mock.patch.object(subprocess, "run"))
        self.launch = self.enterContext(mock.patch.object(subprocess, "Popen"))
        self.launch.return_value.poll.return_value = None
        self.enterContext(mock.patch("time.sleep"))
        self.other = "List of devices attached\nphone-5584 device\nemulator-5554 device\n"
        self.online = self.other + "emulator-5584 device\n"
        self.name = "Black_API_34\r\nOK\r\n"
        self.booted = "1\narm64-v8a\n34\n0\n"

    def test_create_installs_only_when_missing_and_never_overwrites(self):
        self.output.side_effect = ["other", "other\nBlack_API_34"]
        EMU["manage"]("create")
        EMU["manage"]("create")
        install, create = [c.args[0] for c in self.run.call_args_list]
        self.assertEqual(install[1:], ["system-images;android-34;default;arm64-v8a"])
        self.assertEqual(create[1:], ["create", "avd", "-n", "Black_API_34", "-k", install[1],
                                      "-d", "pixel_6"])

    def test_start_waits_for_boot_and_root_then_reuses_the_device(self):
        self.output.side_effect = [
            self.other, "Black_API_34", self.other + "emulator-5584 offline",
            self.online, self.name, "\narm64-v8a\n34\n2000",
            self.online, self.name, "1\narm64-v8a\n34\n2000", "restarting adbd as root",
            self.online, self.name, self.booted,
            self.online, self.online, self.name, self.booted,
        ]
        EMU["manage"]("start")
        EMU["manage"]("start")
        self.launch.assert_called_once()
        cmd = self.launch.call_args.args[0]
        self.assertIn("-no-window", cmd)
        self.assertEqual(cmd[cmd.index("-avd")+1], "Black_API_34")
        self.assertEqual(cmd[cmd.index("-port")+1], "5584")
        self.assertEqual(cmd[cmd.index("-gpu")+1], "swiftshader_indirect")
        self.assertEqual([c.args[0][1:] for c in self.output.call_args_list
                          if c.args[0][-1] == "root"], [("-s", "emulator-5584", "root")])

    def test_wrong_abi_or_api_is_rejected_before_root(self):
        for props in ("1\nx86_64\n34\n2000", "1\narm64-v8a\n35\n2000"):
            self.output.side_effect = [self.online, self.name, props]
            with self.assertRaisesRegex(RuntimeError, "ABI/API"):
                EMU["ready"](root=True)

    def test_foreign_avd_never_receives_root_or_kill(self):
        for action in ("start", "stop"):
            self.output.side_effect = [self.online] * (2 if action == "start" else 1) + ["other\nOK"]
            with self.assertRaisesRegex(RuntimeError, "does not identify"):
                EMU["manage"](action)
        self.launch.assert_not_called()
        self.run.assert_not_called()

    def test_stop_only_kills_the_named_device_once(self):
        self.output.side_effect = [self.online, self.name, "OK", self.other, self.other]
        EMU["manage"]("stop")
        EMU["manage"]("stop")
        self.assertEqual([c.args[0][1:] for c in self.output.call_args_list
                          if c.args[0][-1] == "kill"], [("-s", "emulator-5584", "emu", "kill")])


class ThreadStress(unittest.TestCase):
    def setUp(self):
        self.raw = ""
        for name in STRESS["NAMES"]:
            group = "offscreen" if name == "wait11" else "normal"
            expected = STRESS["PROBES"][group][name]
            self.raw += f"returned {expected}\nBLACK_END {name} 0\n"

    def test_all_probes_and_modes_are_present(self):
        script = STRESS["script"]("/data/local/tmp/black.01234567")
        self.assertEqual(len(set(STRESS["NAMES"])), 42)
        self.assertEqual(script.count("timeout -k 2 60 ./black"), 42)
        self.assertIn("BLACK_OFFSCREEN=1 timeout -k 2 60 ./black wait11.exe", script)
        self.assertIn("BLACK_GAME_ROOT=$PWD BLACK_GAME_EXE=dynamic.exe", script)
        self.assertIn("BLACK_GAME_ROOT=$PWD BLACK_GAME_EXE=static.exe", script)
        self.assertIn("./black wgl.exe", script)
        self.assertEqual(STRESS["check_round"](self.raw, 1), [])

    def test_prebuilt_cli_keeps_all_inputs_and_does_not_rebuild_rust(self):
        root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.enterContext(mock.patch.dict(STRESS["build"].__globals__, ROOT=root))
        target = root / "target"
        target.mkdir()
        for name in [*STRESS["MAIN"], "wait11"]:
            (target / f"{name}.exe").touch()
        cli = root / "black-first"
        cli.write_bytes(b"original")
        with mock.patch.object(subprocess, "run") as run:
            paths = STRESS["build"](root, True, cli)
            self.assertTrue(all(c.args[0][0] == "x86_64-w64-mingw32-gcc" for c in run.call_args_list))
        cli.write_bytes(b"new")
        self.assertEqual(len(set(path.name for path in paths)), 44)
        self.assertEqual(paths[0].name, "black")
        self.assertEqual(paths[0].read_bytes(), b"original")

    def test_return_and_status_checked_independently_even_for_wgl(self):
        raw = self.raw.replace("returned 0x474c2201", "returned 0x3")
        raw = raw.replace("BLACK_END sync 0", "BLACK_END sync 124")
        with mock.patch("builtins.print"):
            self.assertEqual(STRESS["check_round"](raw, 2), ["wgl", "sync"])

    def test_truncated_reordered_or_extra_results_fail(self):
        for raw in (self.raw[:-15], self.raw.replace("BLACK_END sync ", "BLACK_END iocp "),
                    self.raw + self.raw):
            with self.assertRaises(RuntimeError):
                STRESS["check_round"](raw, 1)
