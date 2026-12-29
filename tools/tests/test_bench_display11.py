from pathlib import Path
import runpy
import unittest


bench = runpy.run_path(str(Path(__file__).resolve().parents[1] / "bench-display11"))


class Display11(unittest.TestCase):
    def test_receiver_time_overlaps_the_guest(self):
        log = """profile11 guest n=240 wall_us=960000 cpu_us=360000 encode_us=24000 send_us=96000 bytes=168000000 wait_us=480000 draws=240000
profile11 receiver n=240 cpu_us=300000 execute_us=192000 present_us=360000 draws=240000"""
        stats = bench["lab_profile"](log)
        self.assertEqual(stats["record_ms"], 1.5)
        self.assertEqual(stats["ipc_bytes"], 700000)
        self.assertEqual(stats["total_cpu_ms"], 2.75)
        self.assertEqual(stats["receiver_present_ms"], 1.5)
        with self.assertRaises(SystemExit):
            bench["lab_profile"](log.replace("draws=240000", "draws=239999", 1))

    def test_local_profile_weights_complete_windows(self):
        log = """compat frame11 count=1 elapsed_us=43000 publish_us=7400
compat frame11 count=2 n=1 wall_us=3000 publish_us=1500
compat display11 count=2 n=1 graphics_cpu_us=500 gpu_wait_us=600 dropped=-1 us=[]
compat frame11 count=122 n=120 wall_us=240000 publish_us=60500
compat display11 count=122 n=120 graphics_cpu_us=120500 gpu_wait_us=59900 dropped=-1 us=[]"""
        stats = bench["local_profile"](log)
        self.assertEqual(stats["intervals"], 121)
        self.assertEqual(stats["graphics_cpu_ms"], 1)
        self.assertEqual(stats["gpu_wait_ms"], 0.5)
        with self.assertRaises(SystemExit):
            bench["local_profile"](log.replace("gpu_wait_us=600", "gpu_wait_us=-1"))
