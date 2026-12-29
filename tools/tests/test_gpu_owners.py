from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
import unittest

PATH = Path(__file__).resolve().parents[1] / "gpu-owners"
LOADER = SourceFileLoader("gpu_owners", str(PATH))
SPEC = spec_from_loader(LOADER.name, LOADER)
gpu = module_from_spec(SPEC)
LOADER.exec_module(gpu)

WORK = """21623.45 114113.70
GPU work information.
gpu_id uid total_active_duration_ns total_inactive_duration_ns
1 1000 {system} 12731056546956
1 10134 {game} 5434403088898
"""
RULE = "-" * 40
DUMP = f"""    activeMode={{id=5, hwcId=5, resolution=1904x3040, vsyncRate=165.00 Hz, dpi=409.84x406.40}}
Display 4630946261688083603 HWC layers (top to bottom):
{RULE}
 Layer name
           Z |  Window Type |  Layer Class | Comp Type |  Transform |   Disp Frame (LTRB) |  Source Crop (LTRB)
{RULE}
 Overlay#52
          24 |         2024 |            0 | DISPLAY_DECORATION |          0 |    0    0 1904 3040 |    0.0    0.0 1904.0 3040.0 |  [ ]
{RULE}
 Black#1032
          11 |            0 |            0 |     CLIENT |     ROT_90 |    0    0 1904 3040 |    0.0    0.0 3040.0 1904.0 | 165.00 [*]
{RULE}

Window Infos:
 Other#1
          11 |            0 |            0 |     DEVICE |          0 |    0    0 1 1 |
"""


class GpuOwners(unittest.TestCase):
    def test_window_reports_each_app(self):
        first = WORK.format(system=1_000_000_000, game=5_000_000_000)
        last = WORK.format(system=1_100_000_000, game=7_000_000_000)
        self.assertEqual(gpu.uptime(first), 21623.45)
        names = gpu.packages("package:a.b uid:10134\npackage:c uid:10134,10200\n")
        rows = gpu.owners(gpu.work(first), gpu.work(last), 4, names)
        self.assertEqual([(r["uid"], r["app"], r["ms_per_s"]) for r in rows],
                         [(10134, "a.b, c", 500.0), (1000, "system (SurfaceFlinger)", 25.0)])

    def test_idle_apps_are_left_out_and_new_ones_counted(self):
        rows = gpu.owners({1: 5}, {1: 5, 2: 2_000_000}, 1, {})
        self.assertEqual([(r["uid"], r["app"], r["ms_per_s"]) for r in rows], [(2, "?", 2.0)])

    def test_rejects_unusable_samples(self):
        with self.assertRaises(ValueError):
            gpu.work("GPU work information.\n")
        with self.assertRaises(ValueError):
            gpu.uptime("")
        with self.assertRaises(ValueError):
            gpu.owners({1: 9}, {1: 5}, 1, {})
        with self.assertRaises(ValueError):
            gpu.owners({}, {1: 5}, 0, {})

    def test_layers_stop_at_the_display_table(self):
        self.assertEqual(gpu.layers(DUMP), [
            {"layer": "Overlay#52", "composition": "DISPLAY_DECORATION", "transform": "0", "frame": [0, 0, 1904, 3040]},
            {"layer": "Black#1032", "composition": "CLIENT", "transform": "ROT_90", "frame": [0, 0, 1904, 3040]}])
        self.assertEqual(gpu.refresh(DUMP), 165.0)
        self.assertEqual(gpu.layers(""), [])


if __name__ == "__main__":
    unittest.main()
