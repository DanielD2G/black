"""Run after building black and the two PE fixtures from tools/check-heavy.

    python3 src/jit2/aot/measure.py target/iterate/black

Each CLI invocation is a new process. Measure coverage separately because
BLACK_TIER2_STATS changes the emitted code and thus the module cache key.
"""

import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time


def run(binary, home, **options):
    fixture = Path("target/heavy").resolve()
    env = {k: v for k, v in os.environ.items() if not k.startswith("BLACK_")}
    env.update(HOME=home, BLACK_GAME_ROOT=str(fixture), BLACK_GAME_EXE="heavy.exe", **options)
    start = time.monotonic_ns()
    process = subprocess.run([binary, fixture / "heavy.exe"], env=env, text=True,
                             stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    wall = (time.monotonic_ns() - start) // 1000
    output = process.stdout
    fields = dict(token.split("=", 1) for token in output.split() if "=" in token)
    if (process.returncode or fields.get("translated_instructions") != "1695768"
            or "returned 0x2104efa7" not in output.splitlines()):
        raise SystemExit(output)
    return int(fields["elapsed_us"]), wall, fields


def main(binary):
    root = Path(".local/cycles").resolve()
    root.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=root) as home:
        cold = run(binary, home)
        print(f"cold vm_us={cold[0]} process_us={cold[1]}")
        # Interleave samples to reduce bias from changes in machine load.
        groups = {"disabled": [], "warm": []}
        for i in range(7):
            for mode in (groups if i % 2 else reversed(groups)):
                opts = {"BLACK_AOT": "0"} if mode == "disabled" else {}
                groups[mode].append(run(binary, home, **opts)[:2])
        for mode, samples in groups.items():
            vm, wall = map(statistics.median, zip(*samples))
            print(f"{mode} vm_us={vm} process_us={wall} samples={samples}")

        for i in range(2):
            _, _, fields = run(binary, home, BLACK_TIER2_STATS="1")
            hits = int(fields["cached"])
            total = int(fields["executed"]) + int(fields["fallback"])
            print(f"run={i+1} cached={hits}/{total} compile_ns={fields['compile_ns']}")
            if total != 1695768 or (i == 0 and hits) or (i == 1 and hits * 100 < 95 * total):
                raise SystemExit("Unexpected instruction coverage")


if __name__ == "__main__":
    main(sys.argv[1])
