import io
from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
import unittest

LOADER = SourceFileLoader("gaps12", str(Path(__file__).resolve().parents[1] / "gaps12"))
w = module_from_spec(spec_from_loader(LOADER.name, LOADER))
LOADER.exec_module(w)


def log():
    return """compat trial12 file=1000:0
compat latency12 frame=10 gpu_ns=1000000 display_ns=2000000
compat latency12 frame=11 gpu_ns=6000000 display_ns=8000000
compat trial12 off=0 frames=2
compat latency12 frame=12 gpu_ns=8000000 display_ns=10000000
compat gpu_batch frame=1 calibrated=1 begin_ns=2000000 queued_ns=4000000 enter_ns=4200000 leave_ns=4500000 lead_ns=1000000 idle_ns=4000000 busy_ns=3000000
compat producer12 tid=4 lost=0 away=500000,3000000,17,0,3,0,3000000 record=3500000,2000000,1620,1,0,2
compat owner12 tid=5 end_tid=5 from_ns=1500000 to_ns=3300000 cpu_us=37 major=3 vol=2 inv=0 busy=0 ready=1 op=d3d12.dll!Map
"""


def run_trace(text, **options):
    data = w.trace(io.StringIO(text), **options)
    return list(w.analyze(*data)), data[-1]


class Gaps(unittest.TestCase):
    def test_split_at_signal_and_notification(self):
        rows, stats = run_trace(log())
        self.assertEqual(stats["presents"], 3)
        self.assertEqual(len(rows), 2)
        first, last = rows
        self.assertEqual(first["display_ns"], 6000000)
        self.assertEqual(first["gpu_interval_ns"], 5000000)
        self.assertEqual(first["idle_ns"], 4000000)
        self.assertEqual(last["idle_ns"], 0)
        self.assertEqual(first["producer_ns"], {"away": 2000000, "wake": 500000, "record": 500000, "unknown": 0})
        self.assertEqual(first["away_ns"], {"d3d12.dll!Map": 1500000, "unknown": 500000})
        self.assertEqual(first["spans"][0]["hold_major"], 3)
        self.assertEqual(first["spans"][0]["end_ns"], 3000000)
        self.assertEqual(sum(first["stages_ns"].values()), first["gpu_interval_ns"])

    def test_out_of_band_records_and_tid_change(self):
        rows, _ = run_trace(log().replace("end_tid=5", "end_tid=9"), phase=1, periods=1)
        self.assertEqual(len(rows), 1)
        s = rows[0]["spans"][0]
        self.assertEqual((s["hold_major"], s["hold_cpu_us"]), (-1, -1))

    def test_absent_holder_is_not_a_blocked_call(self):
        rows, _ = run_trace(log().split("compat owner12")[0])
        self.assertEqual(rows[0]["away_ns"], {"unknown": 2000000})
        self.assertFalse(rows[0]["spans"])

    def test_reject_a_gap_in_gpu_coverage(self):
        rows, stats = run_trace(log().replace("idle_ns=4000000", "idle_ns=3000000"))
        self.assertEqual(stats["missing_coverage"], 1)
        self.assertEqual([row["frame"] for row in rows], [12])

    def test_skip_lost_presents(self):
        rows, stats = run_trace(log().replace("display_ns=8000000", "display_ns=-1"))
        self.assertEqual(stats["invalid_intervals"], 2)
        self.assertEqual(rows, [])

    def test_no_overlapping_producers_or_impossible_wakes(self):
        with self.assertRaisesRegex(ValueError, "overlapping"):
            run_trace(log().replace("record=3500000", "record=3200000"))
        with self.assertRaisesRegex(ValueError, "wake"):
            run_trace(log().replace("0,3000000 record", "0,5000000 record"))

    def test_cpu_time_applies_to_the_whole_record_span(self):
        rows, _ = run_trace(log())
        self.assertEqual(rows[0]["record_ns"], {
            "off_cpu_min": 0, "off_cpu_max": 382000, "with_major_fault": 500000,
        })
        rows, _ = run_trace(log().replace("1620,1", "125,0"))
        self.assertEqual(rows[0]["record_ns"], {"off_cpu_min": 373000, "off_cpu_max": 500000})
        rows, _ = run_trace(log().replace("1620,1", "-1,-1"))
        self.assertEqual(rows[0]["record_ns"], {"unknown_cpu": 500000})

    def test_multiple_clips_of_a_single_owner_are_not_multiple_acquisitions(self):
        rows, _ = run_trace(log().replace("3000000,17,0,3,0,3000000",
                                         "1500000,17,0,3,0 away=2100000,1200000,1,0,3,0"))
        self.assertEqual(list(w.owners_by_thread(rows[0]["spans"])), [("d3d12.dll!Map", 5, 1700000, 1)])

    def test_step_is_clipped_to_the_gap_and_is_a_subset_of_record(self):
        annotated = log().replace("1620,1,0,2", "30,0,1,2,0,step-surface-draw,8,3680000,5130000")
        rows, _ = run_trace(annotated)
        self.assertEqual(rows[0]["command_ns"], {"step-surface-draw": 320000})
        worst = rows[0]["worst_pause"]
        self.assertEqual((worst["index"], worst["voluntary"], worst["involuntary"]), (8, 1, 2))
        self.assertEqual(worst["command_off_cpu_min_ns"], 288000)
        self.assertEqual(rows[0]["idle_ns"], 4000000)
        rows, _ = run_trace(annotated.replace("3680000", "4080000"))
        self.assertEqual(rows[0]["command_ns"], {})
        self.assertNotIn("command", rows[0]["worst_pause"])
        with self.assertRaisesRegex(ValueError, "outside"):
            run_trace(annotated.replace("3680000", "3499999"))

    def test_device_borrowed_after_parking_does_not_prove_contention(self):
        rows, _ = run_trace(log().replace("away=", "open="))
        self.assertEqual(rows[0]["parked"], [
            {"phase": "open", "tid": 4, "start_ns": 1000000, "end_ns": 3000000},
        ])
        self.assertEqual(rows[0]["while_parked_ns"], {"d3d12.dll!Map": 1500000})
        self.assertEqual(rows[0]["away_ns"]["unknown"], 0)
        self.assertFalse(rows[0]["spans"])
        rows, _ = run_trace(log().replace("busy=0", "busy=1"))
        self.assertEqual(rows[0]["at_acquisition_ns"], {"pending": 1500000, "unknown": 500000})

    def test_longest_slice_is_not_the_sum_of_separate_waits(self):
        data = list(w.trace(io.StringIO(log()), phase=1, periods=1))
        data[1] = [
            w.Batch(90, 500000, 1000000, 1500000, 1900000, 2000000, 2000000, 2100000),
            w.Batch(94, 2100000, 2600000, 3300000, 4000000, 4100000, 4100000, 6500000),
        ]
        rows = list(w.analyze(*data))
        self.assertEqual(rows[0]["stages_ns"]["driver"], 1100000)
        self.assertEqual(rows[0]["stage_peaks"]["driver"], {
            "batch": 94, "start_ns": 3300000, "end_ns": 4000000, "duration_ns": 700000,
        })
        self.assertEqual(rows[0]["producer_ns"]["away"], 1400000)
        self.assertEqual(rows[0]["producer_peaks"]["away"], {
            "batch": 94, "tid": 4, "start_ns": 2100000, "end_ns": 3000000, "duration_ns": 900000,
        })
        self.assertNotIn("gpu", rows[0]["stage_peaks"])

    def test_peaks_exclude_work_outside_the_gap(self):
        first, last = run_trace(log())[0]
        self.assertEqual(first["producer_peaks"]["away"]["start_ns"], 1000000)
        self.assertEqual(first["producer_peaks"]["record"]["end_ns"], 4000000)
        self.assertEqual(last["stage_peaks"], {})
        self.assertEqual(last["producer_peaks"], {})

    def test_uncovered_and_double_covered_time_cannot_cancel(self):
        data = list(w.trace(io.StringIO(log()), phase=1, periods=1))
        data[1] = [w.Batch(i, *([start] * 6), end) for i, (start, end) in enumerate([
            (1000000, 3000000), (3200000, 5000000), (4800000, 6000000),
        ])]
        self.assertEqual(list(w.analyze(*data)), [])
        self.assertEqual(data[-1]["missing_coverage"], 1)
