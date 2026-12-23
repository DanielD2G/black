import importlib.machinery
import importlib.util
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
loader = importlib.machinery.SourceFileLoader("bench_core", str(TOOLS / "bench-core"))
bench = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(bench)

SAMPLES = """ready 120 1 3
warm calls 1000 00000000cc265fbd 500 3000
pair calls 100 1 10 1
pair calls 400 2 300 3
pair calls 900 3 50 1
done 8000"""


class BenchCore(unittest.TestCase):
    def test_tso_mode_is_validated_before_forwarding(self):
        for mode in ("0", "1", "full"):
            with mock.patch.dict(bench.os.environ, {"BLACK_TSO": mode}, clear=True):
                self.assertEqual(bench.android_tier(), f"BLACK_TSO={mode} ")
        with mock.patch.dict(bench.os.environ, BLACK_TSO="full;exit"), self.assertRaises(ValueError):
            bench.android_tier()

    def test_android_runner_forwards_only_valid_tier_values(self):
        for mode in ("0", "64", "eager"):
            with mock.patch.dict(bench.os.environ, BLACK_TIER2=mode):
                self.assertEqual(bench.android_tier(), f"BLACK_TIER2={mode} ")
        with mock.patch.dict(bench.os.environ, BLACK_TIER2="eager;exit"), self.assertRaises(ValueError):
            bench.android_tier()

    def test_median_of_ratios_is_not_ratio_of_medians(self):
        report = bench.parse(SAMPLES)
        row = report["workloads"]["calls"]
        self.assertEqual((row["black_ns"], row["native_ns"], row["ratio"]), (200, 50, 6))
        self.assertEqual(row["samples"][1]["native_runs"], 3)
        self.assertEqual(row["black_cold_wall_us"], 3000)
        self.assertEqual(report["run_wall_us"], 8000)

    def test_imports_normalize_by_seven_calls_per_iteration(self):
        imports = bench.parse(SAMPLES.replace("calls", "imports"))["workloads"]["imports"]
        self.assertEqual(imports["calls_per_iteration"], 7)
        self.assertEqual(imports["black_ns_per_call"], 200 / 7)
        self.assertEqual(imports["native_ns_per_call"], 50 / 7)

    def test_partial_or_corrupt_results_are_rejected(self):
        for raw in (SAMPLES[:-10], SAMPLES.replace("100 1", "100 0"),
                    SAMPLES.replace("pair calls", "pair other"), SAMPLES + "\nextra"):
            with self.subTest(raw=raw), self.assertRaises((ValueError, StopIteration)):
                bench.parse(raw)

    def setUp(self):
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        lock = runpy.run_path(str(TOOLS / "legion-cycle"))["tablet_lock"]
        lock.__wrapped__.__globals__["LOCK_ROOT"] = self.root
        self.enterContext(mock.patch.object(bench.runpy, "run_path", return_value={"tablet_lock": lock}))
        self.owner = self.root / "droiddeck-test.lock/owner"
        self.adb = self.enterContext(mock.patch.object(bench, "output"))
        self.launch = self.enterContext(mock.patch.object(bench, "launch"))

    def run_android(self):
        return bench.on_device("test", self.root, self.root / "bench_core")

    def test_busy_device_gets_no_commands(self):
        self.owner.parent.mkdir()
        self.owner.write_text("busy")
        with self.assertRaisesRegex(RuntimeError, "already in use"):
            self.run_android()
        self.adb.assert_not_called()
        self.launch.assert_not_called()
        self.assertEqual(self.owner.read_text(), "busy")

    def test_clean_up_failed_run_under_lock(self):
        remote = "/data/local/tmp/black.abcdefgh"
        results = iter(["model", remote, "", ""])

        def device(*cmd):
            self.assertTrue(self.owner.exists())
            self.assertEqual(cmd[:3], ("adb", "-s", "test"))
            return next(results)

        self.adb.side_effect = device
        self.launch.side_effect = subprocess.CalledProcessError(1, "benchmark")
        with self.assertRaises(subprocess.CalledProcessError):
            self.run_android()
        self.adb.assert_called_with("adb", "-s", "test", "shell", f"rm -rf {remote}")
        self.assertFalse(self.owner.parent.exists())

    def test_lost_lock_prevents_launch_and_cleanup(self):
        remote = "/data/local/tmp/black.abcdefgh"

        def device(*cmd):
            if "push" in cmd:
                self.owner.write_text("new owner")
            return remote

        self.adb.side_effect = device
        with self.assertRaisesRegex(RuntimeError, "owner changed"):
            self.run_android()
        self.launch.assert_not_called()
        self.assertEqual(self.adb.call_count, 3)
        self.assertEqual(self.owner.read_text(), "new owner")

    def test_invalid_device_path_never_reaches_cleanup(self):
        self.adb.side_effect = ["model", "/data/local/tmp/black.a;rm -rf"]
        with self.assertRaisesRegex(RuntimeError, "invalid temporary"):
            self.run_android()
        self.assertEqual(self.adb.call_count, 2)
        self.assertFalse(self.owner.parent.exists())


class WorldCounters(unittest.TestCase):
    @staticmethod
    def parse(lines):
        return runpy.run_path(str(TOOLS / "bench/contention.py"))["world_stats"](lines)

    def test_unlocked_io_spans_two_lock_acquisitions(self):
        lines = ("compat world wall_us=5000 held_us=200 held_pct=4.000 acquisitions=3 non_import=1\n"
                 "compat world_import calls=1 held_us=2 acquisitions=2 name=kernel32.dll!ReadFile\n")
        result = self.parse(lines)
        self.assertEqual(result["held_pct"], 4)
        self.assertEqual(result["imports"]["kernel32.dll!ReadFile"]["acquisitions"], 2)
        with self.assertRaisesRegex(ValueError, "inconsistent"):
            self.parse(lines.replace("non_import=1", "non_import=0"))

    def test_reference_has_calls_without_acquisition_counts(self):
        lines = ("compat world wall_us=50 held_us=25 held_pct=50.000 acquisitions=7\n"
                 "compat world_import calls=2 held_us=3 name=kernel32.dll!ReadFile\n")
        result = self.parse(lines)
        self.assertNotIn("acquisitions", result["imports"]["kernel32.dll!ReadFile"])
