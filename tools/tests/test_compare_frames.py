import contextlib
import io
from pathlib import Path
import runpy
import unittest

compare = runpy.run_path(str(Path(__file__).resolve().parents[1] / "compare-frames"))
read = compare["read_run"]


def sample(display="3040x1904", app="1145350"):
    return [f"Steam launch app={app} game={app}", f"compat DXGI Vulkan lab {display} buffers=3",
            "compat audio capacity=4096 submitted=1000 padding=100 missing_frames=5 callbacks=10",
            "compat frame12 count=1 n=1 wall_us=2000 blocks=1",
            "compat audio capacity=4096 submitted=1200 padding=104 missing_frames=9 callbacks=12",
            "compat frame12 count=3 n=2 wall_us=20000 blocks=8 cpu_us=15000 execute_cpu_us=400",
            "compat pacing12 count=3 us=[8000, 12000]"]


class CompareFrames(unittest.TestCase):
    def test_swap_timing_matches_session_and_only_whole_batches(self):
        screen = "12-13 17:37:32.599 I/BlackScreen( 985): "
        lab = "12-13 17:37:33.599 I/BlackLab( 985): "
        def batch(count, n):
            return (lab + f"swap12 count={count} n={n} buffered=1 submit_us=128000 "
                    "send_us=32000 feedback_us=64000 complete_us=16000")
        log = [screen + "Frame 3040x1904", batch(64, 64), batch(128, 64),
               batch(136, 8), screen + "latches=136 fps=21.2"]
        def metrics(lines, total=136):
            return compare["swap_metrics"](lines, "lab 3040x1904 buffers=3", (10, 133), total)
        self.assertEqual(metrics(log), dict(swap_frames=64, swap_submit_ms_frame=2,
                         swap_send_ms_frame=.5, swap_feedback_ms_frame=1, swap_complete_ms_frame=.25))
        for invalid in (log[:-1], log[:2]+log[3:], log[:2]+log[1:], log[1:],
                        [*log, log[-1]], [*log[:3], log[3].replace("985", "987"), log[-1]]):
            with self.assertRaises(ValueError):
                metrics(invalid)
        for old, new in (("buffered=1", "buffered=0"), ("3040", "3000"), ("latches=136", "latches=134"),
                         ("n=64", "n=0"), ("submit_us=128000", "submit_us=-1"), ("send_us", "bad")):
            with self.assertRaises(ValueError):
                metrics([line.replace(old, new) for line in log])
        with self.assertRaises(ValueError):
            metrics(log, 140)
        small = [log[0], batch(1, 1), batch(3, 2), screen+"latches=3"]
        self.assertEqual(read(sample(), (2, 3), 120, small).metrics["swap_frames"], 2)

    def test_present_feedback_requires_matching_windows_and_uses_deferred_denominator(self):
        message = "compat cooperative12 count=3 n=2 deferred=1 polls=11 ack_us=1350"
        lines = sample() + [message]
        m = read(lines, (2, 3), 120).metrics
        self.assertEqual(m["deferred_pct"], 50)
        self.assertEqual(m["polls_frame"], 5.5)
        self.assertEqual(m["ack_ms_deferred"], 1.35)
        for extra in ("count=4", "n=3"):
            bad = message.replace("count=3" if extra.startswith("count") else "n=2", extra)
            self.assertNotIn("polls_frame", read(sample() + [bad], (2, 3), 120).metrics)
        for change in (["deferred=1", "deferred=3"], ["polls=11", "polls=0"], ["ack_us=1350", ""]):
            with self.assertRaisesRegex(ValueError, "cooperative"):
                read(sample() + [message.replace(*change)], (2, 3), 120)
        with self.assertRaisesRegex(ValueError, "cooperative"):
            read(lines + [message], (2, 3), 120)

    def test_match_is_by_elapsed_time_and_never_crosses_a_button_or_gap(self):
        match = compare["match_duration"]
        extra = ["compat frame12 count=5 n=2 wall_us=30000", "compat pacing12 count=5 us=[9000, 21000]"]
        self.assertEqual(match(sample() + extra, 2, .035), (2, 3))
        self.assertEqual(match(sample() + extra, 2, .036), (2, 5))
        self.assertEqual(match(sample() + extra, 4, .030), (4, 5))
        for lines, start in ((sample(), 2), (sample() + extra, 3),
                             (sample() + ["compat XInput read index=0 result=0 packet=2 buttons=0x2"] + extra, 2)):
            with self.assertRaises(ValueError):
                match(lines, start, .04)

    def test_traffic_only_when_transfer_windows_match_frames(self):
        lines = sample()
        lines.insert(-2, "compat geometry12 n=2 count=3 view_bytes=4194304 selected_bytes=2097152 sent_bytes=1048576 packets=4 texture_bytes=3145728")
        lines.insert(-2, "compat transfer12 n=2 count=3 first_bytes=0 changed_bytes=1048576 repeated_bytes=2097152 "
                         "texture_packets=2 batch_bytes=20 texture_cpu_us=4200 geometry_cpu_us=9 batch_cpu_us=1 row_saved_bytes=524288")
        result = read(lines, (2, 3), 120)
        self.assertEqual(result.metrics["geometry_selected_mib_frame"], 1)
        self.assertEqual(result.metrics["geometry_sent_mib_frame"], .5)
        self.assertEqual(result.metrics["geometry_packets_frame"], 2)
        self.assertEqual(result.metrics["geometry_cpu_ms_frame"], .0045)
        self.assertEqual(result.metrics["texture_cpu_ms_frame"], 2.1)
        self.assertEqual(result.metrics["rows_saved_mib_frame"], .25)
        self.assertEqual(result.metrics["repeated_mib_frame"], 1)
        self.assertEqual(result.metrics["changed_mib_frame"], .5)
        lines[-3] = lines[-3].replace("count=3", "count=4")
        self.assertNotIn("texture_cpu_ms_frame", read(lines, (2, 3), 120).metrics)
        self.assertNotIn("geometry_cpu_ms_frame", read(lines, (2, 3), 120).metrics)
        lines[-4] = lines[-4].replace("count=3", "count=4")
        self.assertNotIn("geometry_sent_mib_frame", read(lines, (2, 3), 120).metrics)

    def test_d3d11_legacy_and_resolved_modes_match_without_duplicate_frames(self):
        lines = [line.replace("frame12", "frame11").replace("pacing12", "pacing11")
                 .replace("execute_cpu_us", "publish_cpu_us") for line in sample("1920x1080", "4231820")]
        lines[1] = "compat display11 buffers=2 slots=3 width=1920 height=1080 format=28"
        lines.insert(-2, "compat frame11 count=3 elapsed_us=2100 publish_us=10")
        lines.append("compat display11 count=3 n=2 graphics_cpu_us=300 gpu_wait_us=0 dropped=1 us=[16667]")
        new = read(lines, (2, 3), 120)
        self.assertEqual(new.metrics["publish_cpu_ms_frame"], 0.2)
        self.assertEqual(new.metrics["audio_missing"], 4)
        self.assertEqual(new.display, "lab11 1920x1080 buffers=2 slots=3 format=28")
        chain = ("compat DXGI D3D11 chain1 [780, 438, 1c, 0, 1, 0, 30, 2, 0, 3, 0, 42] "
                 "mode=Some([0, 1, 0, 0, 1]) output=false valid=true busy=false")
        old = lines[:1] + [chain, "compat display11 buffers=2 slots=3"] + lines[2:]
        self.assertEqual(read(old, (2, 3), 120), new)
        for invalid in ("", chain.replace("780", "0"), chain.replace("30, 2", "30, 3"),
                        chain.replace("valid=true", "valid=false")):
            with self.assertRaises(ValueError):
                read(old[:1] + [invalid] + old[2:], (2, 3), 120)
        for src, dst in (("slots=3", "slots=2"), ("format=28", "format=87"), ("width=1920", "width=1280")):
            other = read([s.replace(src, dst) for s in lines], (2, 3), 120)
            with self.assertRaisesRegex(ValueError, "different games"):
                compare["report"]([new, other], 120)
        with self.assertRaises(ValueError):
            read([lines[0], sample()[1]] + lines[2:], (2, 3), 120)

    def test_cumulative_audio_deltas_and_timing(self):
        run = read(sample(), (2, 3), 120)
        self.assertEqual(run.metrics["fps"], 100)
        self.assertEqual(run.metrics["p95_ms"], 12)
        self.assertEqual(run.metrics["p50_ms"], 8)
        self.assertEqual(run.metrics["within_budget_pct"], 50)
        self.assertEqual(run.metrics["cpu_ms_frame"], 7.5)
        self.assertEqual(run.metrics["audio_frames"], 200)
        self.assertEqual(run.metrics["audio_missing"], 4)
        self.assertEqual(run.metrics["audio_missing_pct"], 2)
        log = [line for line in sample() if not line.startswith("compat audio")]
        self.assertNotIn("audio_missing", read(log, (2, 3), 120).metrics)

    def test_audio_events_partition_missing_frames_not_lifetime_high_water(self):
        log = sample()
        log[2] += (" gaps=1 longest_gap_frames=5 missing_neither=2 missing_request=1"
                   " missing_held=1 missing_both=1")
        log[4] += (" gaps=2 longest_gap_frames=5 missing_neither=3 missing_request=3"
                   " missing_held=2 missing_both=1")
        metrics = read(log, (2, 3), 120).metrics
        self.assertEqual(metrics["audio_detail_valid"], 1)
        self.assertEqual(metrics["audio_gap_starts"], 1)
        states = compare["AUDIO_STATES"]
        self.assertEqual([metrics["audio_" + k] for k in states], [1, 2, 1, 0])
        self.assertNotIn("audio_longest_gap_frames", metrics)
        self.assertNotIn("audio_detail_valid", read(sample(), (2, 3), 120).metrics)
        for old, new in [("missing_both=1", "missing_both=2"),
                         ("missing_held=2 missing_both=1", "missing_held=0 missing_both=3"),
                         ("longest_gap_frames=5", "longest_gap_frames=4"),
                         ("gaps=2", "gaps=6"), ("missing_request=3", "")]:
            broken = log.copy()
            broken[4] = broken[4].replace(old, new)
            bad = read(broken, (2, 3), 120).metrics
            self.assertEqual(bad["audio_missing"], 4)
            self.assertEqual(bad["audio_detail_valid"], 0)
            self.assertNotIn("audio_gap_starts", bad)

    def test_different_modes_or_apps_never_share_a_table(self):
        a = read(sample(), (2, 3), 120)
        for other in (sample("1920x1080"), sample(app="2000")):
            with self.assertRaisesRegex(ValueError, "different games"):
                compare["report"]([a, read(other, (2, 3), 120)], 120)
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            compare["report"]([a, a], 120)
        self.assertIn("candidate frames=2:3", out.getvalue())
        self.assertIn("100.000 100.000", out.getvalue())

    def test_bad_boundaries_and_missing_timings_are_rejected(self):
        for lines, interval in [(sample(), (1, 3)), (sample(), (3, 3)), (sample()[:-1], (2, 3)),
                                (sample() + sample(), (2, 3)), (sample()[1:], (2, 3))]:
            with self.assertRaises(ValueError):
                read(lines, interval, 120)
        lines = sample()
        lines[4] = lines[4].replace("missing_frames=9", "missing_frames=0")
        with self.assertRaisesRegex(ValueError, "audio"):
            read(lines, (2, 3), 120)
