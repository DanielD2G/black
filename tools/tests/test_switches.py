"""tools/black-switches.txt, the code and the tools that reach the tablet name the same switches."""
import importlib.machinery
import importlib.util
from pathlib import Path
import re
import subprocess
import sys
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tools"))
loader = importlib.machinery.SourceFileLoader("steam_test", str(ROOT / "tools/steam-test"))
steam = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(steam)

NAME = r"BLACK_[A-Z0-9_]*[A-Z0-9]"


def read_by_code():
    files = subprocess.run(
        ["git", "ls-files", "-co", "--exclude-standard", "src", "native", "android", "build.rs"],
        cwd=ROOT, text=True, capture_output=True, check=True).stdout.split()
    return {name for file in files if file.endswith((".rs", ".c", ".h", ".cpp", ".hpp", ".java")) and (ROOT / file).is_file()
            for name in re.findall(rf'"({NAME})"', (ROOT / file).read_text(errors="replace"))}


class TestSwitches(unittest.TestCase):
    def test_every_switch_is_documented_once(self):
        lines = (ROOT / "tools/black-switches.txt").read_text().splitlines()
        self.assertEqual(lines, sorted(set(lines)))
        self.assertEqual(steam.documented(), read_by_code())

    def test_the_tablet_gets_every_switch(self):
        names = steam.documented()
        wanted = {n for n in names if not n.startswith("BLACK_TEST_")} - steam.TOOLS - {"BLACK_GAME_ARGS"}
        sent, lost = steam.switches(dict.fromkeys(wanted, "1"))
        blocked = steam.OWNED | steam.FOLDERS
        # BLACK_DUMP11=1 creates a device directory later in the run.
        self.assertEqual(set(lost), (wanted & blocked) - {"BLACK_DUMP11"})
        self.assertEqual(set(sent), wanted - blocked)
        self.assertEqual((steam.OWNED | steam.FOLDERS) - names, set())


if __name__ == "__main__":
    unittest.main()
