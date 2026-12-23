from pathlib import Path
import runpy
import tempfile
import unittest


frame = runpy.run_path(str(Path(__file__).resolve().parents[1] / "bench/frame11.py"))
world, validate, thumbnail = (frame[k] for k in ("world", "validate", "thumbnail"))


def interval(start, end, wall=10000, count=20, wait=100, jit=None):
    return "".join(
        f"compat world_thread api=12 frame={end} tid={tid} acquisitions={count if tid == 2 else 0} "
        f"wait_ns={wait if tid == 2 else 0} wall_ns={wall} held_ns=10 from={start}"
        + (f" world_jit_locks={jit if tid == 2 else 0}" if jit is not None else "") + "\n"
        for tid in range(1, 12))


class Frame11(unittest.TestCase):
    def test_shared_blocks_require_zero_jit_locks_for_each_stable_thread(self):
        tail = interval(6, 20, 140000, 280, 1400, jit=0)
        stable = interval(5, 6, jit=0) + tail
        warmup = interval(4, 5, jit=15)
        r = world(warmup + stable, shared=True)
        self.assertTrue(r["passed"])
        self.assertEqual(r["world_jit_locks"], 0)
        bad = interval(5, 6, jit=1) + tail
        r = world(bad, shared=True)
        self.assertFalse(r["passed"])
        self.assertEqual(r["world_jit_locks"], 1)
        self.assertEqual(r["threads"][2]["world_jit_locks"], 1)
        self.assertEqual(r["intervals"][0]["threads"][2]["world_jit_locks"], 1)
        self.assertTrue(world(bad)["passed"])
        for excess in (stable.replace("acquisitions=280", "acquisitions=281"),
                       stable.replace("wait_ns=1400", "wait_ns=1401")):
            self.assertFalse(world(excess, shared=True)["passed"])

    def test_shared_blocks_reject_missing_or_invalid_deltas_even_on_idle_threads(self):
        log = interval(5, 20, jit=0)
        for field in ("", "world_jit_locks=1", "world_jit_locks=-1", "world_jit_locks=x",
                      "world_jit_locks=1 world_jit_locks=0"):
            with self.subTest(field=field), self.assertRaises(ValueError):
                world(log.replace("world_jit_locks=0", field, 1), shared=True)

    def test_mixed_guest_has_independent_job_count_and_checksum(self):
        jobs, extra = divmod(20 * 79 * 8, 6)
        workers = "".join(f'guest debug "frame11 {i:08x} {jobs + (i < extra):08x} 00000001 00000020"\n'
                          for i in range(6))
        log = (workers + 'guest debug "frame11 00000006 2860c879 00000014 0000004f"\n'
               "threads=11 switches=700 active_tid=1\nparallel_invocations=700 parallel_peak=11\nreturned 0x0\n")
        self.assertEqual(validate(log, mix=True)["hash"], "0x2860c879")
        with self.assertRaises(ValueError):
            validate(log)
        for bad in (log.replace("2860c879", "edf65dfd"), log.replace("0000004f", "000000b8"),
                    log.replace(f"{jobs:08x}", "00000001", 1)):
            with self.assertRaises(ValueError):
                validate(bad, mix=True)

    def test_gate_includes_all_threads_and_all_stable_frames(self):
        log = interval(4, 5, count=9000, wait=8000) + interval(5, 6) + interval(6, 20, 140000, 280, 1400)
        r = world(log)
        self.assertTrue(r["passed"])
        self.assertEqual((r["frames"], r["wall_ns"], r["acquisitions_per_frame"]), (15, 150000, 20))
        self.assertEqual(r["threads"][2]["wait_pct"], 1)
        self.assertEqual(r["intervals"][1]["threads"][2]["wait_ns_per_frame"], 100)
        self.assertFalse(world(log.replace("tid=11 acquisitions=0", "tid=11 acquisitions=1"))["passed"])
        self.assertFalse(world(log.replace("wait_ns=1400", "wait_ns=1401"))["passed"])

    def test_percentage_is_weighted_by_elapsed_time(self):
        r = world(interval(5, 6, 1000, 20, 90) + interval(6, 20, 99000, 280, 910))
        self.assertTrue(r["passed"])
        self.assertEqual(r["threads"][2]["wait_pct"], 1)
        self.assertEqual(r["intervals"][0]["threads"][2]["wait_pct"], 9)

    def test_missing_and_malformed_samples_cannot_pass(self):
        valid = interval(5, 20)
        for log in ("", valid + valid, valid.split("\n", 1)[1], valid.replace("tid=1 ", "tid=0 "),
                    valid.replace("from=5", "from=4"), valid.replace("wait_ns=100", "wait_ns=-1"),
                    valid.replace("wall_ns=10000", "wall_ns=700", 1), interval(5, 20, 0),
                    interval(5, 17), interval(5, 10) + interval(11, 20),
                    interval(5, 12) + interval(11, 20), valid.replace("api=12", "api=11")):
            with self.subTest(log=log[:100]), self.assertRaises(ValueError):
                world(log)

    def test_checked_jobs_and_digest(self):
        jobs, extra = divmod(20 * 184 * 8, 6)
        workers = "".join(f'guest debug "frame11 {i:08x} {jobs + (i < extra):08x} 00000001 00000020"\n'
                          for i in range(6))
        result = 'guest debug "frame11 00000006 edf65dfd 00000014 000000b8"\n'
        log = (workers + result + "threads=11 switches=700 active_tid=1\n"
               "parallel_invocations=700 parallel_peak=11\nreturned 0x0\n")
        self.assertEqual(len(validate(log)["workers"]), 6)
        for bad in (workers, log.replace("peak=11", "peak=1"), log.replace("threads=11", "threads=10"),
                    log.replace(f"{jobs:08x}", "00000001", 1),
                    log.replace("00000020", "00000000"), log.replace("returned 0x0", "returned 0xb"),
                    log.replace("edf65dfd", "deadbeef")):
            with self.assertRaises(ValueError):
                validate(bad)

    def test_pixel_corruption_and_missing_draws_are_rejected(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp)
            log = ""
            for f in frame["CAPTURES"]:
                log += f"compat D3D12 capture frame={f} draws=888 clears=1 surface_draws=888\n"
                (directory / f"frame-{f}.rgb").write_bytes(thumbnail(f))
            self.assertEqual(thumbnail(1)[:3], bytes((64, 0, 0)))
            self.assertEqual(thumbnail(2)[:3], bytes((0, 0, 0)))
            self.assertEqual(thumbnail(8)[-3:], bytes((255, 0, 255)))
            frame["check_pixels"](directory, log)
            with self.assertRaises(ValueError):
                frame["check_pixels"](directory, log.replace("draws=888", "draws=887"))
            data = thumbnail(16)
            data[30] ^= 1
            (directory / "frame-16.rgb").write_bytes(data)
            with self.assertRaises(ValueError):
                frame["check_pixels"](directory, log)


if __name__ == "__main__":
    unittest.main()
