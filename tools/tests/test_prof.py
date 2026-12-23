from importlib.machinery import SourceFileLoader
from pathlib import Path
import importlib.util
import json
import tempfile
import unittest

TOOL = Path(__file__).resolve().parents[1] / "prof"
loader = SourceFileLoader("prof", str(TOOL))
spec = importlib.util.spec_from_loader("prof", loader)
prof = importlib.util.module_from_spec(spec)
loader.exec_module(prof)

PERF = """black-perf 1 hz=997 pid=7 freq=1000 start=0 base=1000 os=android exe_size=1 exe=/x/black
S 0 10 1 1 140001000 aaaa 0
S 1 10 1 2 140002000 bbbb 0
S 2 11 0 0 0 2000 3000 4000 5000
T 10 main
T 11 render
W 0 3e8 900000 100000 10 0 0:5 1:2 2:3
C 3e8 handler_ticks=2 writer_us=500
G 140001000 exe+0x1000 exe+0x1000
G 140002000 exe+0x2000 exe+0x1f00
N 2000 libvulkan.so+0x2000 vkQueueSubmit+0x10
N 3000 libc.so+0x3000 memcpy+0x4
N 4000 black+0x4000 ?
N 5000 libc.so+0x5000 __start_thread+0x8
E 3e8 samples=10 dropped=0 stacks=3
"""

LOG = """compat frame12 count=2 n=60 wall_us=1000000 cpu_us=300000 record_us=60000 execute_us=120000 draws=600
compat frame12 count=62 n=60 wall_us=500000 cpu_us=300000 record_us=60000 execute_us=120000 draws=600
compat pacing12 count=2 us=[10000, 20000, 30000]
compat gpu_time frame=1 gpu_ns=5000000 valid=1
compat gpu_pass frame=1 submit=1 pass=3 gpu_ns=2000000 valid=1
perf saved .local/perf/x.perf
"""


class Prof(unittest.TestCase):
    def test_report_attributes_layers_threads_and_frames(self):
        with tempfile.TemporaryDirectory() as tmp:
            run = Path(tmp)
            (run / "black.perf").write_text(PERF)
            (run / "run.log").write_text(LOG)
            args = type("A", (), dict(top=10, binary=None, after=None, before=None, min_draws=0))
            s = prof.build(run, run / "black.perf", run / "run.log", args)
            self.assertEqual(s["schema"], "black-prof/1")
            self.assertEqual(s["sampler"]["samples"], 10)
            self.assertEqual(s["sampler"]["cpu_s"], 1.0)
            owners = {o["name"]: o["pct"] for o in s["owners"]}
            self.assertEqual(owners["guest code"], 70.0)
            layers = {l["name"]: l["self_pct"] for l in s["layers"]}
            self.assertEqual(layers["guest: tier 1"], 50.0)
            self.assertEqual(layers["guest: tier 2"], 20.0)
            self.assertEqual(layers["gpu driver"], 30.0)
            guest = {g["name"]: g for g in s["guest_functions"]}
            self.assertEqual(guest["exe+0x1f00"]["tier2_pct"], 100.0)
            threads = {t["name"]: t for t in s["threads"]}
            self.assertEqual(threads["main"]["guest_tid"], 1)
            self.assertEqual(threads["render"]["cpu_pct"], 30.0)
            self.assertEqual(s["frames"]["frames"], 120)
            self.assertEqual(s["frames"]["fps"], 80.0)
            self.assertEqual(s["frames"]["per_frame_ms"]["execute"], 2.0)
            self.assertEqual(s["frames"]["present_ms"]["p50"], 20.0)
            self.assertEqual(s["gpu"]["passes"][0]["pass"], 3)
            self.assertEqual(s["sampler"]["overhead"]["writer_ms"], 0.5)
            folded = (run / "stacks.folded").read_text()
            self.assertIn("render-11;", folded)
            self.assertIn("vkQueueSubmit 3", folded)
            json.loads((run / "trace.json").read_text())
            self.assertIn("## Frames", (run / "summary.md").read_text())

    def test_diff_marks_noise(self):
        base = {"frames": {"fps": 100.0, "fps_ci95": 5.0, "frame_ms_mean": 10.0, "per_frame_ms": {"cpu": 4.0}},
                "gpu": None, "sampler": {"cores_busy": 2.0, "samples": 1000},
                "owners": [{"name": "guest code", "pct": 50.0}], "guest_functions": [], "host_functions": []}
        new = json.loads(json.dumps(base))
        new["frames"]["fps"] = 103.0
        new["owners"][0]["pct"] = 40.0
        rows = {r["metric"]: r for r in prof.diff(base, new, 5)}
        self.assertEqual(rows["fps"]["verdict"], "noise")
        self.assertEqual(rows["owner: guest code"]["verdict"], "better")


if __name__ == "__main__":
    unittest.main()
