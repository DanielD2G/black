"""The load budget counts retired modules because their indices stay in use."""
from pathlib import Path
import re
import unittest

ROOT = Path(__file__).resolve().parents[2]


class LibraryLimit(unittest.TestCase):
    def test_lifetime_budget(self):
        source = (ROOT / "src/win/dll.rs").read_text()
        limit = re.search(r"const MAX_DLLS: usize = (\d+);", source)[1]
        readme = (ROOT / "README.md").read_text()
        self.assertIn(f"{limit} loads per process, including unloaded libraries", readme)
