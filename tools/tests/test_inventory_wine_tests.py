from io import BytesIO
from pathlib import Path
import sys
import tarfile
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import inventory_wine_tests as wine_tests
sys.path.pop(0)


class WineTestInventory(unittest.TestCase):
    def collect(self, files):
        with tempfile.TemporaryDirectory() as folder:
            archive = Path(folder) / "wine.tar.gz"
            with tarfile.open(archive, "w:gz") as tar:
                for name, content in files.items():
                    data = content.encode()
                    member = tarfile.TarInfo("wine-rev/" + name)
                    member.size = len(data)
                    tar.addfile(member, BytesIO(data))
            rows = wine_tests.collect(archive)
            self.assertEqual(list(Path(folder).iterdir()), [archive])
            self.assertTrue(all(isinstance(value, str) for row in rows for value in row.values()))
            return rows

    def test_parent_sources_conditional_entries_and_helpers(self):
        files = {
            "programs/demo/tests/Makefile.in": "TESTDLL = demo.exe\nSOURCES = main.c\n",
            "programs/demo/tests/main.c": "START_TEST(main)\n",
            "dlls/b/tests/Makefile.in": (
                "TESTDLL = b.dll\nPARENTSRC = ../../a/tests\nSOURCES = common.c helper.c\n"
            ),
            "dlls/b/tests/helper.c": "// START_TEST(ignored)\n",
            "dlls/a/tests/Makefile.in": "TESTDLL = a.dll\nSOURCES = \\\n common.c \\\n helper.c res.rc\n",
            "dlls/a/tests/common.c": "#ifdef A\nSTART_TEST(first)\n#else\n  START_TEST ( second )\n#endif\n",
            "dlls/a/tests/helper.c": "START_TEST(helper)\n",
            "dlls/a/tests/res.rc": "START_TEST(ignored)\n",
            "dlls/a/impl.c": "START_TEST(ignored)\n",
        }
        rows = self.collect(files)
        self.assertEqual(rows, self.collect(dict(reversed(files.items()))))
        self.assertEqual([row["module"] for row in rows], ["a.dll", "a.dll", "b.dll", "b.dll", "demo.exe"])
        self.assertEqual(rows[2]["source"], "dlls/a/tests/common.c")
        self.assertEqual(rows[2]["makefile"], "dlls/b/tests/Makefile.in")
        self.assertEqual(rows[2]["entry"], "START_TEST(first):2, START_TEST(second):4")
        self.assertEqual(rows[3]["source"], "dlls/b/tests/helper.c")
        self.assertEqual(rows[3]["status"], "no_entry")
        self.assertEqual(rows[3]["entry"], "")
        self.assertEqual(rows[4]["status"], "not_run")

    def test_only_selected_vector_sources(self):
        files = {
            "dlls/kernel32/tests/Makefile.in": "TESTDLL = kernel32.dll\nSOURCES = environ.c path.c",
            "dlls/kernelbase/tests/Makefile.in": "TESTDLL = kernelbase.dll\nSOURCES = path.c",
            "dlls/kernel32/tests/environ.c": "START_TEST(environ)",
            "dlls/kernel32/tests/path.c": "START_TEST(path)",
            "dlls/kernelbase/tests/path.c": "START_TEST(path)",
        }
        env, other, path = self.collect(files)
        self.assertEqual(other["status"], "not_run")
        for row, count in [(env, "98"), (path, "137")]:
            self.assertEqual(row["status"], "vector_subset")
            self.assertIn("tools/check-wine-paths", row["evidence"])
            self.assertIn(count, row["evidence"])

    def test_missing_or_unlisted_source(self):
        with self.assertRaisesRegex(ValueError, "missing.c"):
            self.collect({"dlls/a/tests/Makefile.in": "TESTDLL = a.dll\nSOURCES = missing.c"})
        with self.assertRaisesRegex(ValueError, "unlisted.c"):
            self.collect({"dlls/a/tests/unlisted.c": "START_TEST(unlisted)"})
