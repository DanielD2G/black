from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path
import tempfile
import unittest

spec = spec_from_file_location("black_frames", Path(__file__).resolve().parents[1] / "black_frames.py")
frames = module_from_spec(spec)
spec.loader.exec_module(frames)
MS = frames.MS


class Trace:
    def __init__(self):
        self.rows = []

    def event(self, k, t, a=0, b=0, c=0, *, call=0, item=0, tid=11):
        seq = len(self.rows) + 1
        self.rows.append((t * MS, k | (tid << 16), call, item, a, b, c, seq))
        return seq

    def host(self, f, end, draws=250, dispatches=25, api=12):
        self.event(53, end, api, draws, dispatches, call=f, item=end * MS)

    def present(self, f, end, draws=250, dispatches=25):
        self.host(f, end - 5, draws, dispatches)
        self.event(50, end + 1, end * MS, (end - 2) * MS, MS, call=f, item=(end - 4) * MS)

    def origin(self, t=100, site=0x1234, missing=False, cancel=False, armed=True):
        create = self.event(29, t - 50, 0xCA, 13, 0)
        early = self.event(30, t - 20, 0xCA, 14)
        self.event(46, t - 19, 0xCA, create, early)
        if cancel:
            self.event(33, t - 18, 0xCA, early)
        # A more recent close with the same handle must not win.
        self.event(31, t - 10, 0xCA, 16)
        caller = self.event(1, t + 4, (15 << 32) | 1, site, 0x98)
        token = self.event(3, t + 5, 1, 0xCA, call=caller, tid=12)
        self.event(32, t + 5, 0xCA, 0 if missing else early, token, tid=12)
        end = self.event(3, t + 5, 2, 0, call=caller, tid=12)
        self.event(4, t + 6, end, 1, call=caller, tid=12)
        self.event(5 if armed else 45, t + 6, 1, 1, 1, tid=13)
        self.event(28, t + 7, 0, token, 0, tid=13)
        self.event(13, t + 8, (t + 8) * MS, tid=13)
        self.event(14, t + 9, (t + 8) * MS, (t + 9) * MS, 1, tid=14)
        self.event(6, t + 10, item=token, tid=14)
        self.event(8, t + 11, item=token, tid=14)
        self.event(12, t + 11, token, tid=14)
        self.event(7, t + 12, item=token, tid=14)
        return token

    def batch(self, token, f=2, t=100, bid=42, calibrated=True, timings=True, idle=53):
        self.event(10, t + 20, bid, f, (t + 20) * MS, item=token, tid=14)
        self.event(19, t + 21, bid, f, (t + 16) * MS, item=token, tid=14)
        self.event(8, t + 22, item=token, tid=14)
        # Resuming after opening must not alter the batch snapshot.
        self.event(7, t + 23, item=token, tid=24)
        self.event(8, t + 23, item=token, tid=24)
        self.event(11, t + 25, bid, f, (t + 24) * MS, tid=15)
        if timings:
            key = dict(call=(t + 20) * MS, item=(t + 24) * MS)
            self.event(51, t + 61, (t + 28) * MS, (t + 31) * MS, 20 * MS, **key)
            self.event(52, t + 62, (t + 40) * MS if calibrated else 0, idle * MS, 100, **key)

    def analyze(self, **kw):
        return frames.analyze(iter(self.rows), **kw)


class Frames(unittest.TestCase):
    def test_reverse_chain_cuts_and_retry_snapshot(self):
        trace = Trace()
        trace.present(1, 100)
        trace.batch(trace.origin())
        trace.present(2, 160)
        result = trace.analyze()
        self.assertEqual(result["warnings"], [])
        frame, = result["frames"]
        self.assertEqual((frame["id"], frame["source"], frame["ms"]), (2, "display", 60))
        self.assertEqual((frame["coverage"], frame["lead_batch"]), ("complete", 42))
        self.assertTrue(frame["slow"])
        self.assertEqual(frame["stages"], dict(before=20, recording=4, driver=4,
                                               submit=3, after=9, gpu=20))
        self.assertEqual(frame["before_parts"], dict(until_close=0, closed=4, entry=1,
                                                     queue=5, consumer=6, opening=4, unknown=0))
        self.assertEqual(frame["unknown_ms"], 0)
        lot, = frame["lots"]
        self.assertEqual(lot["idle_ms"], 40)
        self.assertEqual(lot["creation_ns"], 50 * MS)
        self.assertEqual(lot["close_ns"], 80 * MS)
        self.assertEqual(lot["close_guest"], 14)
        self.assertEqual(lot["site"], "0x1234")
        self.assertEqual(lot["guest_tid"], 15)
        self.assertEqual(lot["attempts"], 2)
        self.assertEqual(lot["published_ns"], 106 * MS)
        self.assertEqual(lot["restored_ns"], 111 * MS)
        self.assertEqual([lot[k + "_tid"] for k in ("caller", "producer", "waker", "consumer", "submit")],
                         [11, 12, 13, 14, 15])
        times = [step["at_ns"] for step in frame["chain"]]
        self.assertEqual(times, sorted(times))
        self.assertEqual((times[0], times[-1]), (50 * MS, 160 * MS))
        self.assertIn("pantalla", frame["chain"][-1]["name"])

    def test_missing_canceled_or_unarmed(self):
        for kwargs in ({"missing": True}, {"cancel": True}, {"armed": False}):
            with self.subTest(**kwargs):
                trace = Trace()
                trace.present(1, 100)
                trace.batch(trace.origin(**kwargs))
                trace.present(2, 160)
                frame, = trace.analyze()["frames"]
                lot, = frame["lots"]
                if "armed" in kwargs:
                    self.assertIsNone(lot["waker_tid"])
                    self.assertEqual(lot["producer_tid"], 12)
                else:
                    self.assertIsNone(lot["close_id"])
                    self.assertEqual(frame["coverage"], "partial")
                    self.assertEqual(frame["before_parts"]["unknown"], 4)

    def test_circular_head_and_gap_do_not_invent_a_producer(self):
        for head in (True, False):
            trace = Trace()
            token = trace.origin()
            trace.present(1, 100)
            trace.batch(token)
            trace.present(2, 160)
            if head:
                trace.rows = trace.rows[token:]
            else:
                trace.rows[token] = (0, 0, 0, 0, token + 1, token + 1, 0, 0)
            result = trace.analyze()
            frame, = result["frames"]
            self.assertEqual(frame["coverage"], "partial")
            lot, = frame["lots"]
            self.assertEqual(lot["token"], token)
            for field in ("call_id", "producer_tid", "close_id", "waker_tid", "first_ns"):
                self.assertIsNone(lot[field])
            self.assertEqual(frame["before_parts"]["unknown"], 16)
            if not head:
                self.assertTrue(result["warnings"])

    def test_calibration_and_exact_gpu_pair_required(self):
        for case in ("uncalibrated", "begin", "duplicate", "frame"):
            trace = Trace()
            trace.present(1, 100)
            trace.batch(trace.origin(), calibrated=case != "uncalibrated")
            if case == "begin":
                row = trace.rows[-1]
                trace.rows[-1] = (*row[:2], row[2] + 1, *row[3:])
            elif case == "duplicate":
                trace.event(52, 165, 141 * MS, 53 * MS, 100, call=120 * MS, item=124 * MS)
            elif case == "frame":
                row = trace.rows[-3]
                trace.rows[-3] = (*row[:5], 3, *row[6:])
            trace.present(2, 160)
            frame, = trace.analyze()["frames"]
            self.assertEqual(frame["coverage"], "partial", case)
            self.assertIsNone(frame["lead_batch"])
            self.assertEqual(frame["unknown_ms"], 60)
            self.assertEqual(sum(frame["stages"].values()), 0)

    def test_overlap_and_outside_interval_are_clipped(self):
        trace = Trace()
        trace.present(1, 100)
        for i, offset in enumerate((-70, 0, 30, 120)):
            trace.batch(trace.origin(t=100 + offset), t=100 + offset, bid=42 + i)
        trace.present(2, 180)
        frame, = trace.analyze()["frames"]
        self.assertEqual(frame["coverage"], "partial")
        self.assertEqual(frame["batches"], 4)
        self.assertEqual(sum(frame["stages"].values()), 80)
        self.assertEqual(frame["unknown_ms"], 0)
        for lot in frame["lots"]:
            self.assertGreaterEqual(min(lot["stages"].values()), 0)
            self.assertEqual(sum(lot["before_parts"].values()), lot["stages"]["before"])
        self.assertEqual([lot["idle_ms"] for lot in frame["lots"]], [0, 40, 10, 0])

    def test_legacy_log_uses_timestamp_pair_not_gpu_frame_number(self):
        trace = Trace()
        trace.batch(trace.origin(), timings=False)
        with tempfile.TemporaryDirectory() as root:
            path = Path(root) / "run.log"
            path.write_text(
                "compat latency12 frame=1 submit_ns=95000000 display_ns=100000000\n"
                "compat latency12 frame=2 submit_ns=155000000 display_ns=160000000\n"
                "compat gpu_batch frame=912 begin_ns=120000000 queued_ns=124000000 "
                "enter_ns=128000000 leave_ns=131000000 calibrated=1 lead_ns=16000000 "
                "idle_ns=53000000 busy_ns=20000000 deviation_ns=100\n")
            frame, = trace.analyze(log=path)["frames"]
        self.assertEqual(frame["stages"]["before"], 20)
        self.assertEqual(frame["coverage"], "complete")
        self.assertIsNone(frame["control"])

    def test_creation_id_crosses_a_cut_but_an_old_close_does_not(self):
        for cut_after, expected in [(29, "complete"), (30, "partial")]:
            trace = Trace()
            trace.batch(trace.origin())
            trace.present(1, 100)
            trace.present(2, 160)
            pos = next(i for i, row in enumerate(trace.rows) if row[1] & 65535 == cut_after)
            # Insert an explicit cut, retaining the exact IDs of emitted events.
            trace.rows.insert(pos + 1, (0, 0, 0, 0, 0, 0, 0, 0))
            frame, = trace.analyze()["frames"]
            self.assertEqual(frame["coverage"], expected)
            if cut_after == 29:
                self.assertEqual(frame["lots"][0]["creation_ns"], 50 * MS)
            else:
                self.assertIsNone(frame["lots"][0]["close_ns"])

    def test_history_with_no_creation_keeps_the_close_but_is_partial(self):
        trace = Trace()
        trace.present(1, 100)
        trace.batch(trace.origin())
        trace.present(2, 160)
        # Preserve continuous IDs as if collected by an older recorder.
        trace.rows = [(t, 2 if tag & 65535 in (29, 46) else tag, *args)
                      for t, tag, *args in trace.rows]
        frame, = trace.analyze()["frames"]
        self.assertEqual(frame["coverage"], "partial")
        self.assertTrue(frame["linked"])
        self.assertEqual(frame["lots"][0]["close_ns"], 80 * MS)
        self.assertIsNone(frame["lots"][0]["creation_id"])

    def test_same_ordinal_and_workload_control(self):
        trace = Trace()
        trace.present(1, 100)
        for f, t, hi, site, draws in [(2, 100, 140, 1, 251), (3, 140, 180, 2, 250),
                                      (4, 180, 220, 1, 400), (5, 220, 280, 1, 250)]:
            trace.batch(trace.origin(t, site), f=f, t=t, bid=f)
            trace.present(f, hi, draws)
        frame = trace.analyze()["frames"][-1]
        self.assertEqual(frame["control"], 2)
        self.assertIn("15 %", frame["reason"])

    def test_legacy_spirv_label_cannot_bypass_route_match(self):
        trace = Trace()
        trace.host(1, 100, api=11)
        for f, t, hi, site in [(2, 100, 140, 1), (3, 140, 180, 2), (4, 180, 245, 1)]:
            trace.batch(trace.origin(t, site), f=f, t=t, bid=f)
            trace.host(f, hi, api=11)
        result = trace.analyze()
        slow = result["frames"][-1]
        self.assertEqual(slow["api"], 12)
        self.assertEqual(slow["control"], 2)
        self.assertIn("corregida", " ".join(result["warnings"]))

    def test_uncalibrated_host_control_still_requires_the_matching_route(self):
        trace = Trace()
        trace.host(1, 100)
        for f, t, hi, site in [(2, 100, 140, 1), (3, 140, 180, 2), (4, 180, 245, 1)]:
            trace.batch(trace.origin(t, site), f=f, t=t, bid=f, calibrated=False)
            trace.host(f, hi)
        slow = trace.analyze()["frames"][-1]
        self.assertEqual(slow["control"], 2)
        self.assertEqual(slow["coverage"], "partial")
        self.assertIsNone(slow["lead_batch"])
        self.assertEqual(slow["unknown_ms"], slow["ms"])

    def test_host_only_and_nonconsecutive_frames(self):
        trace = Trace()
        trace.host(2, 80, api=11)
        trace.host(6, 100, api=11)
        trace.host(7, 128, api=11)
        trace.host(8, 183, api=11)
        trace.host(9, 182, api=11)
        normal, slow = trace.analyze()["frames"]
        self.assertEqual([normal["id"], slow["id"]], [7, 8])
        self.assertEqual(slow["control"], 7)
        self.assertEqual(slow["source"], "host")
        self.assertEqual(slow["coverage"], "unknown")
        self.assertIn("sin cadena gráfica", slow["reason"])
        self.assertEqual(slow["chain"][-1]["at_ns"], 183 * MS)

    def test_no_control_across_clock_or_scene(self):
        trace = Trace()
        trace.host(1, 100)
        trace.host(2, 130)
        trace.present(24, 1200)
        trace.present(25, 1230)
        trace.host(26, 1300)
        slow = trace.analyze()["frames"][-1]
        self.assertTrue(slow["slow"])
        self.assertIsNone(slow["control"])

    def test_exact_threshold_and_uncalibrated_normal_keep_the_delivery_path(self):
        trace = Trace()
        trace.present(1, 100)
        trace.batch(trace.origin(), calibrated=False)
        trace.present(2, 145)
        frame, = trace.analyze()["frames"]
        self.assertFalse(frame["slow"])
        self.assertEqual(frame["coverage"], "partial")
        self.assertEqual(frame["chain_batch"], 42)
        self.assertIsNone(frame["lead_batch"])
        self.assertEqual(frame["lots"][0]["close_ns"], 80 * MS)
        self.assertEqual(frame["chain"][0]["name"], "Creación de lista")
        self.assertEqual(frame["unknown_ms"], 45)

    def test_additional_nested_turns_are_clipped_and_never_sum_into_stages(self):
        trace = Trace()
        trace.present(1, 100)
        token = trace.origin()
        trace.event(10, 120, 42, 2, 120 * MS, item=token, tid=14)
        trace.event(19, 121, 42, 2, 116 * MS, item=token, tid=14)
        trace.event(8, 122, item=token, tid=14)
        call = trace.event(1, 122, 32 << 32 | 1, 987, 453)
        other = trace.event(3, 123, 1, 0xCB, call=call, tid=35)
        trace.event(6, 124, item=other, tid=31)
        trace.event(47, 125, 42, 2, 120 * MS + 1, item=other, tid=31)
        trace.event(47, 125, 42, 2, 120 * MS, item=other, tid=31)
        trace.event(17, 126, tid=31)
        trace.event(47, 127, 42, 2, 120 * MS, tid=31)
        trace.event(11, 129, 42, 2, 128 * MS, tid=31)
        trace.event(8, 130, tid=31)
        trace.event(8, 131, item=other, tid=31)
        trace.present(2, 160)
        frame, = trace.analyze()["frames"]
        lot, = frame["lots"]
        self.assertEqual(lot["token"], token)
        self.assertIsNone(lot["submit_token"])
        self.assertEqual(lot["turn_count"], 2)
        outer, inner = lot["turns"]
        self.assertEqual((outer["token"], outer["guest_tid"], outer["ms"]), (other, 32, 4))
        self.assertEqual((inner["token"], inner["phase"], inner["ms"]), (None, 17, 2))
        self.assertEqual(frame["unknown_ms"], 60)
        self.assertEqual(sum(frame["stages"].values()), 0)

    def test_frame_hole_but_stable_ids(self):
        trace = Trace()
        trace.present(1, 100)
        trace.event(0, 102, 3, 3)
        token = trace.origin()
        trace.batch(token)
        trace.present(2, 160)
        frame, = trace.analyze()["frames"]
        self.assertEqual(frame["coverage"], "partial")
        self.assertEqual(frame["lots"][0]["token"], token)
        self.assertIsNone(frame["control"])

    def test_empty_and_invalid_threshold(self):
        self.assertFalse(frames.analyze(())["frames"])
        with self.assertRaises(ValueError):
            frames.analyze((), threshold_ms=float("nan"))


if __name__ == "__main__":
    unittest.main()
