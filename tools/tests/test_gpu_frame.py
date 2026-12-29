import csv
from pathlib import Path
import subprocess
import tempfile
import unittest


class Frame(unittest.TestCase):
    def test_missing_operation_timestamps_leave_the_batch_time_intact(self):
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "log"
            log.write_text("""compat gpu_batch frame=2 busy_ns=50 idle_ns=7
compat gpu_op frame=2 pass=1 kind=dispatch pso=00000001 gpu_ns=30
compat gpu_skipped frame=2 submit=1 marks=3
compat gpu_time frame=2 passes=0 submits=1 gpu_ns=50 valid=1 dropped=0
compat gpu_gap frame=2 pass=0 gap_ns=50 dispatches=2 all=0
compat gpu_skipped frame=3 submit=1 marks=7
""")
            tool = Path(__file__).resolve().parents[1] / "gpu-frame"
            out = subprocess.run([tool, log, "2", "2"], text=True, capture_output=True, check=True)
        rows = list(csv.DictReader(out.stdout.splitlines(), delimiter="\t"))
        self.assertEqual([int(r["ns"]) for r in rows], [7, 30, 20])
        self.assertEqual(rows[-1]["missing"], "1")
        self.assertEqual(out.stderr, "GPU report 2 submit 1 is missing 3 operation timestamps\n")

    def test_two_submits_share_one_tail(self):
        # The operation in the first tail has the same pass number as
        # the one before pass 1 in the second submit.
        with tempfile.TemporaryDirectory() as tmp:
            log = Path(tmp) / "log"
            log.write_text("""compat gpu_batch frame=2 busy_ns=10 idle_ns=15
compat gpu_op frame=2 pass=1 kind=dispatch pso=00000001 gpu_ns=7
compat gpu_batch frame=2 busy_ns=100 idle_ns=12
compat gpu_op frame=2 pass=1 kind=indirect pso=00000002 gpu_ns=30
compat gpu_time frame=2 passes=1 submits=2 gpu_ns=110 valid=1 dropped=0
compat gpu_pass frame=2 submit=2 pass=1 target=11 stores=2 gpu_ns=50 pso_first=00000003
compat gpu_gap frame=2 pass=1 gap_ns=42 dispatches=2 all=1
compat gpu_gap frame=2 pass=0 gap_ns=18 dispatches=1 all=0
""")
            tool = Path(__file__).resolve().parents[1] / "gpu-frame"
            out = subprocess.check_output([tool, log, "2", "2"], text=True)
        rows = list(csv.DictReader(out.splitlines(), delimiter="\t"))
        self.assertEqual([r["kind"] for r in rows],
                         ["idle", "dispatch", "tail", "idle", "indirect", "gap", "pass", "tail"])
        self.assertEqual([int(r["ns"]) for r in rows], [15, 7, 3, 12, 30, 12, 50, 8])
        self.assertEqual(rows[5]["missing"], "1")
        self.assertEqual(rows[6]["target"], "11")
        self.assertEqual(rows[6]["stores"], "2")
        self.assertEqual(rows[6]["pso"], "00000003")
