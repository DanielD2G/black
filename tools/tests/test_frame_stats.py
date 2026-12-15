import argparse
import runpy
import unittest
from pathlib import Path

stats = runpy.run_path(str(Path(__file__).resolve().parents[1] / "frame-stats"))
periods = stats["periods"]


def window(count, n, wall):
    return (f"compat frame12 count={count} n={n} wall_us={wall} cpu_us={n * 1000} "
            f"execute_cpu_us={n * 500} blocks={n * 10}")


class FrameStats(unittest.TestCase):
    def test_jit_samples_weight_native_exits_and_exclude_other_windows(self):
        first = window(3, 2, 19000) + " host=99 imports=5 compiled=0 jit_us=0"
        last = window(5, 2, 15000) + " host=50 imports=3 compiled=0 jit_us=0"
        counts = "compat exits12 count=3 total=8 dropped=1 Empty=6 Import=2"
        site = "compat exitsite12 count=3 tid=3 reason=Empty pc=exe+0x23 n=5"
        rows = [first, counts, site, last, "compat exits12 count=5 total=2 dropped=0 Import=2"]
        period, = periods(rows)
        summary = period.summary(jit=True)
        self.assertIn("exit_samples=10 lost_exit_sites=1 exits=Empty=60.00%,Import=40.00%", summary)
        self.assertIn("exit_t3_Empty@exe+0x23=5", summary)
        selected, = periods(rows, frames=(4, 5))
        self.assertIn("exit_samples=2 lost_exit_sites=0 exits=Import=100.00%", selected.summary(jit=True))
        partial, = periods(rows[:-1])
        self.assertNotIn("exit_samples", partial.summary(jit=True))
        for invalid in ([counts, counts], [site], [counts, site, site],
                        [counts.replace("total=8", "total=9")], [counts, site.replace("Empty", "Import")]):
            with self.assertRaisesRegex(ValueError, "inconsistent native exit"):
                list(periods([first, *invalid]))


    def test_weights_frames_and_excludes_windows_that_straddle_input(self):
        before, after = periods([
            window(3, 2, 40000),
            "compat XInput read index=0 result=0 packet=1 buttons=0x2",
            window(6, 3, 900000),
            "compat pc12 count=6 total=100 dropped=0 tid=1 n=100 fn=old+0x1 hits=70",
            "compat XInput read index=0 result=0 packet=2 buttons=0x0",
            window(7, 1, 10000),
            "compat pc12 count=7 total=30 dropped=2 tid=3 n=10 fn=test.dll+0x2 hits=8",
            "compat pc12 count=7 total=30 dropped=2 tid=4 n=20 fn=test.dll+0x2 hits=12",
            "compat XInput read index=0 result=0 packet=3 buttons=0x0",
            window(11, 4, 90000),
        ])
        self.assertIn("fps=50.00", before.summary())
        self.assertEqual(after.windows, 2)
        self.assertEqual(after.summary(), "press=1 buttons=0x2 frames=7-11 n=5 fps=50.00 "
                         "cpu_ms/frame=1.00 execute_cpu_ms/frame=0.50 blocks/frame=10 "
                         "samples=30 dropped=2 test.dll+0x2=20")

    def test_jit_counters_require_all_included_windows_and_weight_by_frames(self):
        first = window(2, 2, 30000) + " host=30 imports=6 compiled=1 jit_us=900"
        last = window(5, 3, 50000) + " host=80 imports=19 compiled=0 jit_us=0"
        for api in ("11", "12"):
            rows = [row.replace("frame12", "frame" + api) for row in (first, last)]
            period, = periods(rows)
            self.assertNotIn("host/frame=", period.summary())
            self.assertIn("host/frame=22.00 imports/frame=5.00 compiled/frame=0.20 jit_ms/frame=0.180",
                          period.summary(jit=True))
            rows[0] = rows[0].split(" compiled=")[0]
            partial, = periods(rows)
            with self.assertRaisesRegex(ValueError, "incomplete JIT"):
                partial.summary(jit=True)
            selected, = periods(rows, frames=(3, 5))
            self.assertIn("jit_ms/frame=0.000", selected.summary(jit=True))

    def test_link_flush_windows_keep_totals_separate_from_top_sites(self):
        rows = [window(3, 2, 19000), "compat links12 count=3 total=9 full=7 dropped=1",
                "compat linksite12 count=3 tid=3 reason=crt caller=exe+0x23 n=7 full=5",
                window(5, 2, 15000), "compat links12 count=5 total=2 full=1 dropped=0",
                "compat linksite12 count=5 tid=3 reason=crt caller=exe+0x23 n=1 full=1"]
        group, = periods(rows)
        self.assertIn("flush/frame=2.75 full_flush/frame=2.00 lost_sites=1 full_t3_crt@exe+0x23=6",
                      group.summary(threads=True))
        self.assertNotIn("flush/frame", group.summary())
        partial, = periods(rows[:-2])
        self.assertNotIn("flush/frame", partial.summary(threads=True))
        for bad in (rows[-2], rows[-1], rows[-1].replace("n=1", "n=2")):
            with self.assertRaisesRegex(ValueError, "link flush"):
                list(periods([*rows, bad]))

    def test_pacing_weights_individual_frames_and_rejects_incomplete_logs(self):
        rows = [window(20, 19, 190000), "compat pacing12 count=20 us=" + str([10000] * 19),
                window(21, 1, 110000), "compat pacing12 count=21 us=[110000]"]
        group, = periods(rows)
        self.assertIn("p50_ms=10.00 p95_ms=10.00 p99_ms=110.00 max_ms=110.00 "
                      "over_30fps_budget=1 over_100ms=1", group.summary(pacing=True))
        selected, = periods(rows, frames=(21, 21))
        self.assertIn("p50_ms=110.00", selected.summary(pacing=True))
        partial, = periods(rows[:-1])
        with self.assertRaisesRegex(ValueError, "missing frame intervals"):
            partial.summary(pacing=True)
        for extra in ["[1]", "[10000, 100000]", "[110000", "[110000]"]:
            with self.assertRaisesRegex(ValueError, "frame intervals"):
                list(periods([*rows, "compat pacing12 count=21 us=" + extra] if extra == "[110000]"
                             else [*rows[:-1], "compat pacing12 count=21 us=" + extra]))

    def test_cpu_share_uses_measured_time_and_requires_complete_intervals(self):
        rows = [window(2, 1, 2000), "compat cpu12 count=2 ns=1000800 t1=1000800",
                window(5, 3, 13000), "compat cpu12 count=5 ns=3000000 t4=2000000"]
        group, = periods(rows)
        self.assertNotIn("cpu_share=", group.summary())
        self.assertIn("cpu_share=4=49.99%,1=25.01%,other=25.00%", group.summary(threads=True))
        partial, = periods(rows[:-1])
        self.assertNotIn("cpu_share=", partial.summary(threads=True))
        selected, = periods(rows, frames=(3, 5))
        self.assertIn("cpu_share=4=66.67%,other=33.33%", selected.summary(threads=True))
        for bad in (rows[-1], "compat cpu12 count=5 ns=3000000 t1=3000001",
                    "compat cpu12 count=5 ns=0 t1=0"):
            with self.assertRaisesRegex(ValueError, "thread CPU"):
                list(periods([*rows[:-1], bad] if bad != rows[-1] else [*rows, bad]))

    def test_d3d11_uses_present_cost_and_ignores_legacy_markers(self):
        rows = ["compat frame11 count=1 elapsed_us=500 publish_us=120",
                "compat frame11 count=2 n=1 wall_us=40000 cpu_us=10000 publish_cpu_us=1200 blocks=5",
                "compat pc11 count=2 total=15 dropped=1 tid=1 fn=a.dll+0xc hits=8",
                "compat pc12 count=2 total=15 dropped=1 tid=1 fn=b.dll+0xc hits=7"]
        period, = periods(rows)
        self.assertIn("fps=25.00 cpu_ms/frame=10.00 publish_cpu_ms/frame=1.20", period.summary())
        self.assertEqual(period.samples, {"a.dll+0xc": 8})
        with self.assertRaisesRegex(ValueError, "mixed graphics"):
            list(periods(rows + [window(3, 1, 10000)]))

    def test_transfer_requires_a_matching_texture_total_and_valid_cpu_times(self):
        geom = "compat geometry12 count=2 n=2 view_bytes=12 selected_bytes=6 sent_bytes=4 packets=1 texture_bytes=8"
        tx = ("compat transfer12 count=2 n=2 batch_bytes=128 batch_cpu_us=500 geometry_cpu_us=900 "
              "texture_cpu_us=120 texture_packets=2 first_bytes=4 changed_bytes=4 repeated_bytes=0")
        def summary(line):
            group, = periods([geom, line, window(2, 2, 10000), window(4, 2, 10000)])
            return group.summary()

        self.assertIn("transfer_frames=2 batch_B/frame=64 first_B/frame=2 changed_B/frame=2", summary(tx))
        self.assertIn("texture_packets/frame=1.0 batch_cpu_ms/frame=0.250 geometry_cpu_ms/frame=0.450", summary(tx))
        self.assertNotIn("batch_cpu_ms/frame", summary(tx.replace("=500", "=-1")))
        self.assertNotIn("transfer_frames", summary(tx.replace("count=2", "count=1")))
        with self.assertRaisesRegex(ValueError, "inconsistent transfer"):
            summary(tx.replace("first_bytes=4", "first_bytes=9"))

    def test_only_coincident_geometry_intervals_contribute_to_traffic(self):
        sample = "compat geometry12 count={} n={} view_bytes=120 selected_bytes=60 sent_bytes=32 packets=1 texture_bytes=8"
        lines = [sample.format(2, 2), window(2, 2, 10000),
                 "compat pc12 count=2 total=12 dropped=0 tid=1 fn=a.dll+0xc hits=3",
                 sample.format(3, 2), window(3, 1, 25000), sample.format(5, 2), window(5, 2, 20000)]
        group, = periods(lines)
        self.assertIn("geometry_frames=4 views_B/frame=60 selected_B/frame=30 sent_B/frame=16", group.summary())
        first, second, third = periods(lines, windows=True)
        self.assertIn("a.dll+0xc=3", first.summary())
        self.assertNotIn("geometry_frames", second.summary())
        self.assertEqual(third.start, 4)
        with self.assertRaisesRegex(ValueError, "incomplete geometry"):
            list(periods(["compat geometry12 count=2 n=2", window(2, 2, 10000)]))

    def test_only_rising_buttons_split_a_run(self):
        current, = periods([
            "compat XInput read index=0 result=0 packet=1 buttons=0x1000",
            window(2, 1, 10000),
            window(3, 1, 10000),
            "compat XInput read index=0 result=0 packet=2 buttons=0x1000",
            window(4, 1, 10000),
        ])
        self.assertEqual((current.press, current.windows), (1, 2))

    def test_frame_selection_discards_partial_windows_and_their_samples(self):
        log = []
        for count, n, tid in [(3, 99, 4), (6, 30, 4), (9, 50, 8), (12, 99, 8)]:
            log.extend([window(count, 3, 15000),
                        f"compat pc12 count={count} total=100 dropped=1 tid={tid} n={n}"])
        log.insert(4, "compat pc12 count=6 total=100 dropped=1 tid=2 n=10")
        group, = periods(log, frames=stats["frame_range"]("2:11"))
        self.assertEqual((group.start, group.end), (4, 9))
        self.assertIn("samples=200 dropped=2 block_samples=8=25.00%,4=15.00%,2=5.00%,other=55.00%",
                      group.summary(threads=True))
        self.assertEqual(len(list(periods(log, frames=(4, 9), windows=True))), 2)
        self.assertEqual(list(periods(log, frames=(5, 8))), [])
        for invalid in ("0:3", "5:2", "5", "1:2:3", "-1:5"):
            with self.assertRaises(argparse.ArgumentTypeError):
                stats["frame_range"](invalid)

    def test_thread_shares_validate_counts(self):
        line = "compat pc12 count=1 total=10 dropped=0 tid=2 n=6"
        with self.assertRaisesRegex(ValueError, "duplicate thread"):
            list(periods([window(1, 1, 100), line, line]))
        group, = periods([window(1, 1, 100), line, line.replace("tid=2", "tid=3")])
        with self.assertRaisesRegex(ValueError, "more thread"):
            group.summary(threads=True)

    def test_rejects_gaps_and_invalid_durations(self):
        for records in ([window(4, 3, 1), window(8, 2, 1)], [window(6, 3, 0)]):
            with self.assertRaises(ValueError):
                list(periods(records))
