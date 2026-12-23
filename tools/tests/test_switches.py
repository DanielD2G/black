"""docs/switches.md, the code and the tools that reach the tablet name the same switches."""
from pathlib import Path
import re
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
import black_bench as bench

NAME = r"BLACK_[A-Z0-9_]*[A-Z0-9]"
REACH_TABLET = 4  # sections


def read_by_code():
    files = subprocess.run(
        ["git", "ls-files", "-co", "--exclude-standard", "src", "native", "android", "build.rs"],
        cwd=ROOT, text=True, capture_output=True, check=True).stdout.split()
    return {name for file in files if file.endswith((".rs", ".c", ".h", ".cpp", ".hpp", ".java")) and (ROOT / file).is_file()
            for name in re.findall(rf'"({NAME})"', (ROOT / file).read_text(errors="replace"))}


def documented():
    text = (ROOT / "docs/switches.md").read_text()
    # The last section lists the retired ones.
    return [{name for line in section.splitlines() if line.startswith("| `")
             for name in re.findall(f"`({NAME})`", line.split("|")[1])}
            for section in text.split("\n## ")[1:-1]]


def forwarded(name):
    try:
        return bool(bench.runtime_options({name: "1"}))
    except ValueError:
        return True


class TestSwitches(unittest.TestCase):
    def test_every_switch_is_documented_once(self):
        sections = documented()
        names = set().union(*sections)
        self.assertEqual(sum(map(len, sections)), len(names))
        self.assertEqual(read_by_code() - names, set(), "missing from docs/switches.md")
        self.assertEqual(names - read_by_code(), set(), "nobody reads them")

    def test_the_tablet_gets_every_switch_and_no_retired_one(self):
        steam = (ROOT / "tools/steam-test").read_text()
        wanted = set().union(*documented()[:REACH_TABLET])
        lost = {name for name in wanted if not forwarded(name) and not re.search(rf"\b{name}=", steam)}
        self.assertEqual(lost, set())
        self.assertEqual(set(bench.RUNTIME_SWITCHES) - read_by_code(), set())


if __name__ == "__main__":
    unittest.main()
