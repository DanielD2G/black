import contextlib
import importlib.machinery
import importlib.util
import io
from pathlib import Path
import subprocess
import sys
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

loader = importlib.machinery.SourceFileLoader("compare_probes", str(Path(__file__).resolve().parents[1] / "compare-probes"))
tool = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(tool)


def sample(us=10, host=8, result=42, instructions=70, imports=0):
    out = (f"private-guest-text\nelapsed_us={us} host_dispatches={host} compiled_blocks=4\n"
           f"phase=entry translated_instructions={instructions} dispatches=777 imports_called={imports}\n"
           f"returned {result:#x}\n")
    return subprocess.CompletedProcess([], 0, out, "private-stderr")


class CompareProbesTest(unittest.TestCase):
    def setUp(self):
        self.run = self.enterContext(mock.patch.object(tool.subprocess, "run"))
        self.out = self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.err = self.enterContext(contextlib.redirect_stderr(io.StringIO()))
        self.args = ["--baseline", "old", "--current", "new", "--samples", "3", "test.exe"]

    def test_order_medians_and_two_unmeasured_rounds(self):
        self.run.side_effect = [sample(9999, 999)] * 4 + [
            sample(90, 16), sample(61, 4), sample(55, 1), sample(80, 8), sample(70, 2), sample(60, 6),
        ]
        self.assertEqual(tool.main(self.args), 0)
        order = [call.args[0][0].name for call in self.run.call_args_list]
        self.assertEqual(order, ["old", "new", "new", "old"] * 2 + ["old", "new"])
        self.assertEqual(self.run.call_args.kwargs["stderr"], subprocess.DEVNULL)
        self.assertEqual(self.out.getvalue(),
                         "test.exe samples=3 baseline_elapsed_us=80 current_elapsed_us=60 elapsed_us_change=-25.00% "
                         "baseline_host_dispatches=8 current_host_dispatches=4 host_dispatches_change=-50.00%\n")
        self.assertEqual(self.err.getvalue(), "")

    def test_paired_ratios_preserve_order_and_exclude_warmups(self):
        self.run.side_effect = [sample(2), sample(30),
                                sample(90), sample(100), sample(40), sample(40),
                                sample(100), sample(200)]
        self.assertEqual(tool.main(self.args + ["--paired", "--warmup", "1"]), 0)
        report = self.out.getvalue()
        self.assertIn("elapsed_us_change=-10.00%", report)
        self.assertIn("paired_median=-10.00% paired_mad_pp=10.00 faster=2 tied=1", report)

    def test_paired_changes_do_not_use_ratio_of_marginal_medians(self):
        self.run.side_effect = [sample(100), sample(200), sample(11), sample(10),
                                sample(200), sample(100)]
        self.assertEqual(tool.main(self.args + ["--paired", "--warmup", "0"]), 0)
        report = self.out.getvalue()
        self.assertIn("elapsed_us_change=+0.00%", report)
        self.assertIn("paired_median=+10.00% paired_mad_pp=60.00 faster=1 tied=0", report)

    def test_separate_references_for_multiple_probes(self):
        self.run.side_effect = [sample(), sample(12), sample(result=8, imports=1), sample(result=8, imports=1)]
        self.assertEqual(tool.main(["--baseline", "old", "--samples", "1", "--warmup", "0", "a.exe", "b.exe"]), 0)
        self.assertEqual([call.args[0][1].name for call in self.run.call_args_list], ["a.exe"] * 2 + ["b.exe"] * 2)
        self.assertEqual(self.run.call_args.args[0][0], tool.CURRENT)
        self.assertEqual(len(self.out.getvalue().splitlines()), 2)
        self.assertIn("elapsed_us_change=+20.00%", self.out.getvalue())

    def test_invariants_apply_across_binaries_and_rounds_including_warmup(self):
        for key, changed in [("result", sample(result=88)), ("translated_instructions", sample(instructions=71)),
                             ("imports_called", sample(imports=1))]:
            for index in (1, 4, 9):
                with self.subTest(key=key, index=index):
                    self.err.seek(0)
                    self.err.truncate()
                    self.run.side_effect = [sample()] * index + [changed]
                    self.assertEqual(tool.main(self.args), 1)
                    self.assertIn(key + " changed", self.err.getvalue())
                    self.assertNotIn("private", self.err.getvalue())
                    self.assertEqual(self.out.getvalue(), "")

    def test_missing_ambiguous_or_failed_samples_do_not_disclose_child_output(self):
        invalid = [sample(0), sample(host=0), sample(instructions=0), OSError("private"),
                   subprocess.TimeoutExpired(["private"], 60, output="private"),
                   subprocess.CompletedProcess([], 1, sample().stdout),
                   subprocess.CompletedProcess([], 0, "private")]
        for line in ("returned ", "imports_called=", "translated_instructions=", "elapsed_us=", "host_dispatches="):
            invalid.append(subprocess.CompletedProcess([], 0, sample().stdout.replace(line, "private")))
        for extra in ("returned 0x2a", "elapsed_us=1", "stopped: private"):
            invalid.append(subprocess.CompletedProcess([], 0, sample().stdout + extra))
        for item in invalid:
            with self.subTest(item=item):
                self.run.side_effect = [item]
                self.assertEqual(tool.main(self.args), 1)
                self.assertEqual(self.out.getvalue(), "")
                self.assertNotIn("private", self.err.getvalue())

    def test_invalid_round_counts_fail_before_execution(self):
        for args in (["--samples", "0"], ["--warmup", "-1"]):
            with self.assertRaises(SystemExit) as caught:
                tool.main(self.args + args)
            self.assertEqual(caught.exception.code, 2)
        self.run.assert_not_called()

class AndroidPairs(unittest.TestCase):
    def setUp(self):
        self.checks = 0

        @contextlib.contextmanager
        def lock(serial):
            self.assertEqual(serial, "test-device")
            def check():
                self.checks += 1
            yield check

        self.game = None
        def require_idle(serial):
            if self.game:
                raise RuntimeError("a game is open")
        self.enterContext(mock.patch.multiple(tool.steamroid, tablet_lock=lock, require_idle=require_idle))
        self.calls = []
        self.folder = "/data/local/tmp/black.abcd1234"
        self.result = "".join(f"BLACK-SAMPLE {key}\n{sample(us=50 if key == 'a' else 30).stdout}"
                              for key in "abba")
        self.enterContext(mock.patch.object(tool.subprocess, "run", side_effect=self.adb))
        self.out = self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.err = self.enterContext(contextlib.redirect_stderr(io.StringIO()))
        self.args = ["--serial", "test-device", "--baseline", "ref", "--samples", "2",
                     "--warmup", "0", "test.exe"]

    def adb(self, args, **kwargs):
        self.assertEqual(args[:3], ["adb", "-s", "test-device"])
        self.calls.append(args[3:])
        out = ""
        if "mktemp" in args[-1]:
            out = self.folder + "\n"
        if "for pair" in args[-1]:
            self.assertIn("for pair in ab ba", args[-1])
            out = self.result
        return subprocess.CompletedProcess(args, 0, out, "")

    def test_android_pair_reuses_inputs_and_checks_ownership_before_every_command(self):
        self.assertEqual(tool.main(self.args), 0)
        self.assertIn("elapsed_us_change=-40.00%", self.out.getvalue())
        self.assertEqual(self.checks, len(self.calls))
        self.assertEqual(len(self.calls), 6)
        self.assertTrue(self.calls[2][1].endswith("target/aarch64-linux-android/release/black"))
        self.assertEqual(self.calls[3][-1], self.folder+"/probe.exe")
        self.assertTrue(self.calls[-1][-1].endswith("rmdir " + self.folder))

    def test_android_sends_binaries_once_for_a_sequence_of_probes(self):
        self.assertEqual(tool.main(self.args + ["two.exe", "three.exe"]), 0)
        pushed = [args[-1] for args in self.calls if args[0] == "push"]
        self.assertEqual(pushed, [self.folder + "/" + name for name in ("a", "b", "probe.exe", "probe.exe", "probe.exe")])
        self.assertEqual(len(self.out.getvalue().splitlines()), 3)
        self.assertEqual(self.checks, len(self.calls))
        self.assertEqual(len(self.calls), 10)

    def test_orders_and_measurement_failures_are_private_and_release_staging(self):
        self.result = self.result.replace("BLACK-SAMPLE b", "BLACK-SAMPLE a")
        self.assertEqual(tool.main(self.args), 1)
        self.assertIn("unordered", self.err.getvalue())
        self.assertNotIn("private", self.err.getvalue())
        self.assertIn("rmdir", self.calls[-1][-1])

    def test_running_session_and_unexpected_paths_stop_before_transfer(self):
        self.game = "Hades II"
        self.assertEqual(tool.main(self.args), 1)
        self.assertFalse(self.calls)
        self.game = None
        self.folder = "/data/local/tmp/black.abcdefgh/.."
        self.assertEqual(tool.main(self.args), 1)
        self.assertEqual(len(self.calls), 1)
        self.assertNotIn("rmdir", self.calls[-1][-1])
