from pathlib import Path
import runpy
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))


check = runpy.run_path(str(Path(__file__).resolve().parents[1] / "check-tier2"))


class CheckTier2(unittest.TestCase):
    def test_quiet_gate_needs_both_the_margin_and_a_one_sided_result(self):
        regression = check["regression"]
        self.assertFalse(regression([1.03] * 7))
        self.assertFalse(regression([0.99] + [1.06] * 6))
        self.assertFalse(regression([1.0] + [1.06] * 6))
        self.assertTrue(regression([1.031] * 7))
        self.assertEqual(check["interval"](range(9)), (1, 7))
        with self.assertRaises(ValueError):
            check["interval"]([1.06] * 5)

    def test_frame_limit_sums_both_tiers_and_checks_each_warm_frame(self):
        bench = runpy.run_path(str(Path(__file__).resolve().parents[1] / "bench-core"))
        log = "\n".join(f"tier-frame frame={i} n1={999 if i < 5 else 1} n2={200 if i == 5 else 2} "
                        "to1=1 to2=1 loads=0 spills=0 edges=[] imports={}" for i in range(14))
        frames = bench["draw_transitions"](log)
        self.assertEqual(check["peak_entries"](dict(transitions=frames, warmup=5, frames=9)), 201)
        with self.assertRaises(ValueError):
            bench["draw_transitions"](log.replace("frame=10 ", "frame=9 "))

    def test_each_case_compares_the_same_pair_and_preserves_its_sign(self):
        def sample(a, b):
            return {"workloads": {"a": {"hash": "01", "black_ns": a},
                                  "b": {"hash": "02", "black_ns": b}}}

        pairs = [(sample(2, 3), sample(1, 9)), (sample(4, 3), sample(10, 9)),
                 (sample(4, 3), sample(2, 9))]
        self.assertEqual(check["compare"]("core", pairs), {"a": 2, "b": 1 / 3})

    def test_fps_compares_time_per_frame(self):
        self.assertEqual(check["compare"]("draw", [({"fps": 400}, {"fps": 200})]), {"draw": 0.5})

    def test_divergent_results_are_not_speedups(self):
        def sample(digest):
            return {"workloads": {"a": {"hash": digest, "black_ns": 1}}}

        with self.assertRaises(ValueError):
            check["compare"]("core", [(sample("01"), sample("02"))])

    def test_each_contention_worker_is_checked_in_both_modes(self):
        def sample(solo, mixed):
            return {"workloads": {"a": {"hash": "01", "black": {"solo_ns": solo, "mixed_ns": mixed}}}}

        self.assertEqual(check["compare"]("contention", [(sample(4, 5), sample(2, 10))]),
                         {"a/solo": 2, "a/mixed": 0.5})
