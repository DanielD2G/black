"""Capture integrity and the portable report, without a game or a GPU."""
import importlib.util
import json
import os
import sys
import tempfile
import unittest
from importlib.machinery import SourceFileLoader
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
import black_trace as trace

loader = SourceFileLoader("prof", str(TOOLS / "prof"))
prof = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(prof)
MS = trace.MS


class Session(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.run = Path(tmp.name)
        self.path = self.run / "black.trace"

    def record(self, rows, flight=False, total=None, lost=0):
        with self.path.open("wb") as out:
            out.write(trace.ROW.pack(trace.MAGIC, 2, 64, 45 * MS, MS, flight, 2_000 * MS, 500 * MS))
            for row in rows:
                out.write(trace.ROW.pack(*row))
            out.write(trace.ROW.pack(300 * MS, 65535, total or len(rows), len(rows), lost, 1, 0, 0))

    def host(self, seq, frame, end):
        return end * MS, 53 | (23 << 16), frame, end * MS, 11, 123, 3, seq

    def test_partial_write_preserves_frames_without_fabricating_a_footer(self):
        self.record([self.host(1, 1, 100), self.host(2, 2, 160)])
        self.path.write_bytes(self.path.read_bytes()[:-25])
        result = trace.session(self.run)
        self.assertFalse(result["capture"]["complete"])
        self.assertIsNone(result["capture"]["dropped"])
        self.assertEqual(result["frames"][0]["ms"], 60)
        self.assertIn("incompleto", " ".join(result["warnings"]))

    def test_missing_and_duplicate_rows_have_explicit_gaps(self):
        self.record([self.host(1, 1, 100), self.host(3, 2, 160), self.host(3, 3, 230)])
        rec = trace.Recording(self.path)
        self.assertEqual([r[1] & 65535 for r in rec.checked()], [53, 0, 53, 0])
        self.assertFalse(rec.capture["complete"])
        self.record([self.host(1, 1, 100), self.host(3, 2, 160)], flight=True, total=3)
        result = trace.session(self.run)
        self.assertTrue(result["capture"]["complete"])
        self.assertEqual(result["frames"][0]["coverage"], "partial")

    def test_unlocated_drops_invalidate_controls(self):
        rows = [self.host(i, i, t) for i, t in enumerate((100, 130, 190), 1)]
        self.record(rows)
        self.assertEqual(trace.session(self.run)["frames"][-1]["control"], 2)
        self.record(rows, lost=2)
        data = trace.session(self.run)
        self.assertIsNone(data["frames"][-1]["control"])
        self.assertFalse(data["capture"]["complete"])

    def test_short_phases_require_complete_groups_in_one_frame(self):
        def group(seq, start, end, tid=5):
            tag = tid << 16
            return [(end, tag | 301, start, 7, 100 | (200 << 32), 40, 0, seq),
                    (end, tag | 302, start, 1 | (2 << 16) | (1 << 32), 30 << 32, 1, 0, seq+1),
                    (end, tag | 304, start, 80, 0, 0, 120 << 32, seq+2)]
        rows = [self.host(1, 1, 100), self.host(2, 2, 160)]
        rows += group(3, 99*MS, 101*MS)  # crosses the boundary
        rows += group(6, 110*MS, 111*MS)
        rows += group(9, 115*MS, 116*MS)
        rows += group(12, 120*MS, 121*MS)[:2]  # missing breakdown
        rows += group(14, 120*MS, 121*MS, 6)[2:]  # wrong worker
        self.record(rows)
        data = trace.session(self.run)
        frame, = data["frames"]
        self.assertEqual(frame["spans"], [])
        worker, = frame["brief"]
        self.assertEqual(worker["phases_ns"], [200, 400, 80, 0, 0, 0])
        self.assertEqual(worker["phases_count"], [2, 4, 2, 0, 0, 0])
        self.assertEqual(worker["step_ns"], [160, 0, 0, 0, 0, 0, 0, 240])
        self.assertEqual(worker["polling_ns"], 60)
        self.assertEqual(data["activity"], [])

    def test_clipping_nested_spans_and_sampling_time(self):
        name = int.from_bytes(b"Wait", "little")
        self.record([self.host(1, 1, 100), self.host(2, 2, 160),
                     (180 * MS, 67 | (5 << 16), name, 0, 150 * MS, 7, 0, 3),
                     self.host(4, 3, 190), (235 * MS, 70, 123, 37, 55, 0, 0, 5)])
        cpu = SimpleNamespace(t0=10, freq=1000, perf={"head": {"mono_us": 100000}, "stacks": {}})
        data = trace.session(self.run, model=cpu)
        a, b = data["frames"]
        self.assertEqual([(s["name"], s["ms"]) for s in a["spans"]], [("Muestra de CPU", 0), ("Wait", 10)])
        self.assertEqual(a["spans"][0]["at_ns"], 145 * MS)
        self.assertEqual(a["spans"][0]["tid"], 37)
        self.assertEqual(b["spans"][0]["ms"], 20)
        self.assertEqual(data["activity"][0]["ms"], 30)

    def test_known_sleep_is_visible_in_the_diagnosis_and_has_a_control(self):
        sleep = int.from_bytes(b"Sleep", "little")
        self.record([self.host(1, 1, 100), self.host(2, 2, 130),
                     (196*MS, 69 | (5 << 16), sleep, 0, 131*MS, 7, 0, 3),
                     self.host(4, 3, 197)], flight=True)
        frame = trace.session(self.run)["frames"][-1]
        self.assertEqual(frame["control"], 2)
        self.assertIn("Sleep", frame["reason"])
        self.assertEqual(frame["spans"][0]["ms"], 65)
        self.assertEqual(frame["spans"][0]["detail"], "Hilo invitado 7")

    def test_closing_thread_window_survives_long_background_sleeps(self):
        # The list is closed 30 ms into this frame. Only the last 10 ms
        # before that belong to the calibrated gap for this batch.
        frame = dict(id=3, slow=True, control=None, ms=60, start_ns=100*MS, end_ns=160*MS,
                     coverage="complete", lead_batch=9, reason="", lots=[
                         dict(id=9, close_tid=7, close_ns=130*MS, before_parts={"until_close": 10})])
        rows = [(160*MS, 65 | (i << 16), 0, 0, 100*MS, i, 0, i) for i in range(10, 70)]
        rows.extend([(128*MS, 61 | (7 << 16), 0, 0, 115*MS, 6, 0, 70),
                     (145*MS, 63 | (7 << 16), 0, 0, 128*MS, 6, 0, 71),
                     (158*MS, 62 | (7 << 16), 0, 0, 150*MS, 6, 0, 72)])
        trace.activity(SimpleNamespace(rows=lambda: iter(rows)), [frame], None)
        self.assertEqual(frame["close_activity"]["spans_ms"],
                         {"Espera de World": 8, "Ejecución traducida": 2})
        self.assertNotIn("polling_ms", frame["close_activity"])
        self.assertEqual(frame["close_activity"]["world_waits"], 1)
        self.assertEqual(len(frame["spans"]), 48)
        self.assertEqual({s["id"] for s in frame["spans"] if "Hilo de cierre" in s["detail"]},
                         {70, 71})
        self.assertIsNone(trace.closing_window(dict(frame, coverage="partial")))

    def test_polling_reports_wall_time_inside_translation_not_as_extra_work(self):
        frame = dict(id=5, slow=True, control=None, ms=60, start_ns=100*MS, end_ns=160*MS,
                     coverage="complete", lead_batch=9, reason="", lots=[
                         dict(id=9, close_tid=7, close_ns=135*MS, before_parts={"until_close": 15})])
        # Only half of the first span falls in [120, 135]. Its 8 ms of
        # polling contribute at least 3 and at most 5. The second adds 2.
        rows = [(125*MS, 63 | (7 << 16), 8*MS, 90, 115*MS, 1, 1, 1),
                (130*MS, 63 | (7 << 16), 2*MS, 21, 125*MS, 1, 1, 2),
                (133*MS, 63 | (8 << 16), 3*MS, 20, 130*MS, 2, 1, 3),
                (140*MS, 61 | (8 << 16), 0, 0, 133*MS, 2, 0, 4),
                (145*MS, 61 | (8 << 16), 0, 0, 140*MS, 2, 0, 5)]
        trace.activity(SimpleNamespace(rows=lambda: iter(rows)), [frame], None)
        activity = frame["close_activity"]
        self.assertEqual(activity["polling_ms"], dict(lower=5, upper=7))
        self.assertEqual(activity["spans_ms"], {"Ejecución traducida": 10})
        self.assertEqual(activity["concurrent_poll"], dict(tid=8, guest=2, lower=3, upper=3, world_ms=2))
        self.assertIn("En paralelo, el hilo invitado 2", frame["reason"])
        self.assertIn("5.000–7.000 ms", frame["reason"])
        self.assertIn("WFE 8.000 ms", frame["spans"][0]["detail"])

    def test_invalid_or_legacy_counter_cannot_imply_zero_wait(self):
        for waited, version in [(6*MS, 1), (0, 0)]:
            frame = dict(id=3, slow=True, control=None, ms=60, start_ns=100*MS, end_ns=160*MS,
                         coverage="complete", lead_batch=1, reason="", lots=[
                             dict(id=1, close_tid=7, close_ns=130*MS, before_parts={"until_close": 10})])
            rows = [(125*MS, 63 | (7 << 16), 0, 0, 120*MS, 1, 1, 1),
                    (130*MS, 63 | (7 << 16), waited, 50, 125*MS, 1, version, 2)]
            trace.activity(SimpleNamespace(rows=lambda: iter(rows)), [frame], None)
            self.assertNotIn("polling_ms", frame["close_activity"])

    def test_queue_wait_matches_only_its_release_identity(self):
        self.record([self.host(1, 1, 100), (110*MS, 24, 12, 0, 111, 222, 10, 2),
                     (120*MS, 34, 66, 0, 99, 111, 0, 3), (125*MS, 34, 87, 0, 12, 111, 0, 4),
                     self.host(5, 2, 130)])
        span, = trace.session(self.run)["frames"][0]["spans"]
        self.assertEqual(span["ms"], 15)
        self.assertIn("fence 0xde", span["detail"])

    def test_safe_inline_report_and_legacy_mode(self):
        payload = '</script><script>alert("&")</script>'
        data = trace.session(self.run, {"schema": "black-prof/1", "run": {"id": payload}})
        path = trace.render(self.run, data)
        html = path.read_text()
        self.assertNotIn(payload, html)
        inline = html.split('id="session">', 1)[1].split("</script>", 1)[0]
        self.assertEqual(json.loads(inline), data)
        self.assertEqual(json.loads((self.run / "session.json").read_text()), data)

    def test_lost_trace_recovers_only_observed_intervals_from_log(self):
        log = self.run / "run.log"
        log.write_text("".join(
            f"compat latency12 frame={i} submit_ns={(t - 8)*MS} display_ns={t*MS}\n"
            for i, t in [(1, 100), (2, 133), (3, 208), (5, 300)]))
        data = trace.session(self.run, {"schema": "black-prof/1"}, log=log)
        self.assertIsNone(data["capture"])
        self.assertIn("Falta black.trace", " ".join(data["warnings"]))
        self.assertEqual([(f["id"], f["ms"], f["slow"]) for f in data["frames"]],
                         [(2, 33, False), (3, 75, True)])
        for f in data["frames"]:
            self.assertEqual(f["source"], "display")
            self.assertEqual(f["coverage"], "unknown")
            self.assertIsNone(f["control"])
            self.assertEqual(f["lots"], [])

    def test_newest_run_without_log_works_from_the_command_line(self):
        for stamp, name in enumerate(("20261229-000000-label", "1798550153040-123"), 1):
            directory = self.run / name
            directory.mkdir()
            perf = directory / "black.perf"
            perf.write_text("black-perf 1 hz=997 freq=1000 start=0\n")
            os.utime(perf, (stamp, stamp))
        with patch.object(prof, "RUNS", self.run):
            self.assertEqual(prof.resolve_run(None), (directory, perf, None))
            self.assertEqual(prof.main(["view"]), 0)
        self.assertTrue((directory / "index.html").exists())

    def test_unknown_schema_rejected(self):
        self.path.write_bytes(bytes(128))
        with self.assertRaises(ValueError):
            trace.Recording(self.path)
