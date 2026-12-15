"""Record resolved calls in Black's own PE suite, keeping expected stops separate."""
from collections import defaultdict
import os
from pathlib import Path
import runpy
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def collect(directory):
    suite = runpy.run_path(str(ROOT / "tools/probe-suite.py"))
    runner = ROOT / "target/inventory-mac/release/black"
    clean = {k: v for k, v in os.environ.items() if not k.startswith("BLACK_")}
    seen = defaultdict(set)
    for mode, group in suite["PROBES"].items():
        env = dict(clean)
        if mode.startswith("offscreen"):
            env["BLACK_OFFSCREEN"] = "1"
        for name in group:
            exe = directory / (name + ".exe")
            if not exe.is_file() or exe.is_symlink():
                raise ValueError(f"build the PE suite first, missing {exe}")
            result = subprocess.run([runner, exe], cwd=directory.parent, env=env, timeout=60,
                                    capture_output=True, text=True, errors="replace")
            if not suite["check"]([name], mode, result):
                raise ValueError(f"probe {name} diverged: {result.stdout[-400:]} {result.stderr[-200:]}")
            for line in result.stderr.splitlines():
                if line.startswith("black-inventory\t"):
                    module, op = line.split("\t", 1)[1].split("!", 1)
                    label = "negative" if mode.endswith("negative") else "positive"
                    seen[module.lower(), op, label].add(name)
    if not seen:
        raise ValueError("instrumented binary did not report any calls")
    return [dict(module=dll, symbol=symbol, outcome=kind, probes=",".join(sorted(probes)))
            for (dll, symbol, kind), probes in sorted(seen.items())]
