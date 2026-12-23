from pathlib import Path
import runpy
import unittest

gpu = runpy.run_path(str(Path(__file__).resolve().parents[1] / "bench/gpu.py"))


class GPU(unittest.TestCase):
    def test_first_present_is_not_a_measured_interval(self):
        row = gpu["timing"]((0xd1 << 56) | (113 << 40) | (6000 << 20) | 2400)
        self.assertEqual(row, dict(first_present_ms=113, warm_s=.6, frame_ms=2.5,
                                   process_cpu_ms=1, fps=400))
        for value in [0xd1100004, 0xd100000000000001, 0xd100000000100000]:
            with self.assertRaises(ValueError):
                gpu["timing"](value)

    def test_profile_excludes_warmup_and_requires_contiguous_frames(self):
        log = "\n".join(f"compat gpu frame={i} passes=8 loads=0 stores=1 resolves=0 full_copies=0 "
                        f"submits=1 pipelines=2 upload_bytes={int(i == 1)} buffer_copies=3"
                        for i in range(1, 242))
        rows = gpu["counters"](log)
        self.assertEqual([r["frame"] for r in rows], list(range(2, 242)))
        self.assertTrue(all(not r["upload_bytes"] and r["buffer_copies"] == 3 for r in rows))
        for corrupt in [log.split("\n", 1)[1], log.rsplit("\n", 1)[0],
                        log.replace("frame=2 ", "frame=1 "), log.replace("passes=8", "passes=-1"),
                        log.replace("submits=1", ""), log.replace("loads=0", "loads=0 loads=2")]:
            with self.assertRaises(ValueError):
                gpu["counters"](corrupt)

    def test_blended_sprites_include_motion_texture_wrap_and_gaps(self):
        pixels = gpu["sprites"](1)

        def at(x, y):
            start = (y * 3040 + x) * 4
            return pixels[start:start+4]

        self.assertEqual(at(0, 3), bytes.fromhex("000000ff"))
        self.assertEqual(at(2, 3), bytes.fromhex("040000ff"))
        self.assertEqual(at(21, 22), bytes.fromhex("04aaaaff"))
        self.assertEqual(at(23 * 76 + 2, 79), bytes.fromhex("020000ff"))
        with self.assertRaisesRegex(ValueError, "x=0 y=0"):
            gpu["check_frame"]("gpu2d", 1, b"\x01" + pixels[1:], "native")

    def test_shadow_composite_and_letterboxed_bilinear_edges(self):
        pixels = gpu["scaled_scene"](0)

        def at(x, y):
            start = (y * 3040 + x) * 4
            return pixels[start:start+4]

        self.assertEqual(at(0, 96), bytes.fromhex("000000ff"))
        self.assertEqual(at(0, 97), bytes.fromhex("182848ff"))
        self.assertEqual(at(506, 150), bytes.fromhex("472858ff"))
        self.assertEqual(at(507, 150), bytes.fromhex("902870ff"))
        self.assertEqual(at(13, 438), bytes.fromhex("182f48ff"))
        self.assertEqual(at(13, 439), bytes.fromhex("184948ff"))
        self.assertEqual(at(13, 1806), bytes.fromhex("18c848ff"))
        self.assertEqual(at(13, 1807), bytes.fromhex("000000ff"))
        self.assertEqual(gpu["scene_pixel"](1, 0, 0), at(507, 150))
        for mode in ("fsr1", "fsr1-fused"):
            with self.assertRaisesRegex(ValueError, "missing sharpening"):
                gpu["check_frame"]("gpu3d", 0, pixels, mode)
        with self.assertRaisesRegex(ValueError, "expected"):
            gpu["check_frame"]("gpu3d", 0, pixels, "native")
