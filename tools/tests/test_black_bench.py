from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import black_bench as bench


def sample():
    events = [bench.Event(ms, phase, 0, 0, 0)
              for ms, phase in zip((0, 200, 400, 600, 45600), bench.PHASES)]
    lines = []
    for index, event in enumerate(events):
        count = [1, 2, 3, 4, 10][index]
        lines += [f"compat bench phase={event.phase} ms={event.ms} count={count} elapsed_us={1000*event.ms+12500}",
                  f"compat bench input={index} ms={event.ms}"]
        if index == 3:
            lines += ["compat frame12 count=4 n=3 wall_us=600000 cpu_us=2000",
                      "compat pacing12 count=4 us=[200000, 200000, 200000]",
                      "compat cpu12 count=4 ns=2000000 t8=2000000",
                      "compat frame12 count=6 n=2 wall_us=15000000 cpu_us=1200 imports=5",
                      "compat pacing12 count=6 us=[5000000, 10000000]",
                      "compat cpu12 count=6 ns=1200000 t1=1200000",
                      "compat imports12 count=6 fast=2 dispatcher=3 sleep=1"]
    lines += ["compat frame12 count=10 n=4 wall_us=30000000 cpu_us=1000 imports=7",
              "compat pacing12 count=10 us=[5000000, 10000000, 8000000, 7000000]",
              "compat cpu12 count=10 ns=2500000 hosts=2 t1=1500000",
              "compat cpu_ns12 count=10 t1=1500000", "compat cpu_ns12 count=10 t9=1000000",
              "compat imports12 count=10 fast=5 dispatcher=2 sleep=0",
              'guest debug "bench pad verified"', "compat bench complete=1 count=10", "returned 0x0"]
    return events, "\n".join(lines)


class BenchTests(unittest.TestCase):
    def test_proposal_timing_and_normalization(self):
        events = bench.read()
        self.assertEqual(bench.encode(events), bench.PROPOSAL.read_bytes())
        self.assertEqual(events[-1].ms, 90000)
        self.assertEqual([next(e.ms for e in events if e.phase == phase) for phase in bench.PHASES],
                         [0, 15000, 30000, 45000, 90000])
        self.assertEqual([e.ms for e in bench.read(quick=True)], [i*200 for i in range(len(events))])
        self.assertTrue(all(a.ms < b.ms for a, b in zip(events, events[1:])))

    def test_rejects_invalid_phase_order_time_and_state(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "test.pad"
            source = bench.encode(sample()[0])
            for old, new in ((b"0 menu", b"1 menu"), (b"slot", b"menu"), (b"erebo", b"new"),
                             (b"600 route", b"100 route"), (b"45600 end", b"45599 end"),
                             (b"end 0", b"end 1"), (b"slot 0", b"slot 65536"),
                             (b"route 0 0", b"route 0 -32769"), (b"slot", b"slot 0"),
                             (b"menu", b"menu\xff")):
                path.write_bytes(source.replace(old, new))
                with self.subTest(new=new), self.assertRaises(ValueError):
                    bench.read(path)

    def test_rollup_excludes_menu_and_uses_every_cpu_slice(self):
        events, output = sample()
        stats = bench.summary(output, events, probe=True)
        for item in ("startup_ms=12.500", "route_ms=45000.000", "frames=6", "fps=0.133",
                     "p95_ms=10000.000", "p99_ms=10000.000", "cpu_ms_t1=2.700",
                     "cpu_ms_t9=1.000", "imports_fast=7", "imports_dispatcher=5"):
            self.assertIn(item, stats.split())
        self.assertNotIn("cpu_ms_t8", stats)

    def test_interrupted_pacing_row_keeps_only_complete_metrics(self):
        events, output = sample()
        broken = output.replace("us=[5000000, 10000000]", "us=[5000000compat gpu count=6")
        stats = bench.summary(broken, events)
        for item in ("frames=6", "route_ms=45000.000", "fps=0.133", "pacing_discarded=1",
                     "percentiles=unavailable", "cpu_ms_t1=2.700"):
            self.assertIn(item, stats.split())
        self.assertNotRegex(stats, r"p(50|95|99)_ms=")
        for old, new in (("n=2", "n=3"), ("wall_us=15000000", "wall_us=0"),
                         ("compat pacing12 count=6", "missing")):
            with self.subTest(old=old), self.assertRaises(ValueError):
                bench.summary(broken.replace(old, new), events)
        with self.assertRaises(ValueError):
            bench.summary(broken, events, probe=True)

    def test_no_partial_or_failed_runs(self):
        events, output = sample()
        for old, new in [("complete=1", "complete=0"), ("input=3", "input=4"), ("input=2 ms=400", "input=2 ms=399"),
                         ("cpu_ns12 count=10 t9", "cpu_ns12 count=10 t1"), ("t9=1000000", "t9=999999"),
                         ("compat pacing12 count=6", "lost"), ("n=4", "n=3"), ("fast=2", "fast=3"),
                         ("bench pad verified", "unconfirmed"), ("returned 0x0", "returned 0x4")]:
            with self.subTest(old=old), self.assertRaises(ValueError):
                bench.summary(output.replace(old, new), events, probe=True)

    def test_runtime_options_are_validated_before_shell_exports(self):
        self.assertEqual(bench.runtime_options({"BLACK_TIER2": "eager"}), "export BLACK_TIER2=eager")
        self.assertEqual(bench.runtime_options({"BLACK_AFFINITY": "off"}), "export BLACK_AFFINITY=off")
        self.assertEqual(bench.runtime_options({"BLACK_NATIVE_CRT": "0"}), "export BLACK_NATIVE_CRT=0")
        self.assertEqual(bench.runtime_options({"BLACK_TSO": "1"}), "export BLACK_TSO=1")
        for key in ("BLACK_AFFINITY", "BLACK_TIER2", *bench.RUNTIME_SWITCHES):
            with self.assertRaises(ValueError):
                bench.runtime_options({key: "1; exit"})

    def test_switches_that_do_not_reach_the_game_are_named(self):
        env = {"BLACK_OTHER": "1", "BLACK_QUEUE12": "0", "BLACK_GPU_OPS": "0", "PATH": "/bin"}
        self.assertEqual(bench.ignored_options(env), ["BLACK_OTHER"])
        self.assertEqual(bench.runtime_options({"BLACK_GPU_OPS": "feb474cb,copies"}),
                         "export BLACK_GPU_OPS=feb474cb,copies")
        with self.assertRaises(ValueError):
            bench.runtime_options({"BLACK_GPU_OPS": "0; exit"})

    def test_display_rate_accepts_default_or_supported_integer(self):
        for rate in ("0", "24", "165", "240"):
            self.assertEqual(bench.runtime_options({"BLACK_TARGET_FPS": rate}),
                             f"export BLACK_TARGET_FPS={rate}")
        for rate in ("", "23", "241", "165.0", "120; exit", "024", "-1"):
            with self.assertRaises(ValueError):
                bench.runtime_options({"BLACK_TARGET_FPS": rate})

    def test_switches_are_opt_in_and_independently_reversible(self):
        self.assertEqual(bench.runtime_options({"BLACK_OTHER": "1"}), "")
        for key in bench.RUNTIME_SWITCHES:
            for value in ("0", "1"):
                self.assertEqual(bench.runtime_options({key: value}), f"export {key}={value}")
            for value in ("2", "off", "1\n", ""):
                with self.assertRaises(ValueError):
                    bench.runtime_options({key: value})

    def test_process_metrics_include_tier_and_parallelism(self):
        output = ("threads=3 switches=8 active_tid=1\nparallel_invocations=7 parallel_peak=3\n"
                  "tier2 guest=11 arm=22 compile_ns=100 executed=40 fallback=5 cuts=[]\n")
        metrics = " ".join(bench.process_metrics(output))
        cached = output.replace(" cuts=", " cached=29 cuts=")
        self.assertEqual(metrics, " ".join(bench.process_metrics(cached)))
        for field in ("threads=3", "guest_switches=8", "parallel_peak=3", "tier2_compile_ns=100", "tier2_executed=40"):
            self.assertIn(field, metrics.split())
