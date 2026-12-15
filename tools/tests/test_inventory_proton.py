from collections import Counter
import csv
import importlib.util
import os
from pathlib import Path, PurePosixPath
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import call, patch


spec = importlib.util.spec_from_file_location("inventory_proton", Path(__file__).resolve().parents[1] / "inventory_proton.py")
inventory = importlib.util.module_from_spec(spec)
spec.loader.exec_module(inventory)


class ProtonInventoryTests(unittest.TestCase):
    def test_native_review_requires_a_registered_source(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "probes").mkdir()
            (root / "probes/screen-frames.cpp").touch()
            runner = root / "probes/native.txt"
            files = ["probes/screen-frames.cpp"]
            case = "native:screen-frames"
            runner.write_text("screen-frames2\n")
            self.assertFalse(inventory._test_exists(root, files, case))
            runner.write_text("screen-frames\n")
            self.assertTrue(inventory._test_exists(root, files, case))
            self.assertFalse(inventory._test_exists(root, [], case))

    def test_patch_reviews_require_exact_objects_and_reproducible_evidence(self):
        patch = dict(source="x.patch", object="a" * 40, kind="patch", status="revisar")
        other = dict(patch, source="helper.sh", status="linux", kind="script")
        review = dict(source=patch["source"], object=patch["object"], state="verified",
                      behavior="Copia sin retener el búfer.", evidence="src/win.rs,probes/test.c",
                      test="probe:test", pending="Solo datos sin compresión.")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ("src/win.rs", "probes/test.c"):
                (root / name).parent.mkdir()
                (root / name).touch()
            (root / "src/escape").symlink_to(root.parent)
            for invalid in ([], [review, review], [dict(review, source="z.patch")],
                            [dict(review, object="b" * 40)], [dict(review, state="done")],
                            [dict(review, pending=" ")], [dict(review, behavior="")],
                            [dict(review, test="rust:absent")], [dict(review, test="probe:other")],
                            [dict(review, test="")], [dict(review, state="missing")],
                            [dict(review, evidence="src/win.rs")], [dict(review, evidence="")],
                            [dict(review, evidence="probes/../src/win.rs")],
                            [dict(review, evidence="probes/missing.c")],
                            [dict(review, evidence="src/escape/fake.rs")]):
                with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                    inventory.attach_reviews([patch, other], invalid, root)
            inventory.attach_reviews([patch, other], [review], root)
            self.assertEqual(patch["behavior"], review["behavior"])
            self.assertEqual(other["state"], "")
            skip = dict(review, evidence="", test="", state="out_of_scope")
            inventory.attach_reviews([patch], [skip], root)
            self.assertEqual(patch["state"], "out_of_scope")

    def test_reads_pinned_objects_and_only_actual_gitlinks(self):
        modules = """
[submodule "Font"]
    path = fonts/liberation-fonts
    url = https://example.org/fonts
[submodule "unused"]
    path = absent
    url = https://example.org/absent
"""
        tree = (
            "040000 tree a\tfonts\0"
            "160000 commit b\tfonts/liberation-fonts\0"
            "100644 blob c\tfonts/readme\0"
            "100644 blob d\tREADME.md\0"
            "040000 tree e\tpatches\0"
            "040000 tree f\tpatches/dxvk/disabled\0"
            "100644 blob g\tpatches/dxvk/disabled/sample.patch\0"
            "100644 blob h\tpatches/wine-hotfixes/pending/ntdll-example.patch\0"
            "100644 blob i\tpatches/dxvk/keep-pending-work.patch\0"
        )
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder)
            with patch.object(inventory, "_git", side_effect=[modules, tree]) as git:
                data = inventory.collect(path)
                self.assertEqual(git.call_args_list, [
                    call(path, "show", f"{inventory.REV}:.gitmodules"),
                    call(path, "ls-tree", "-r", "-t", "-z", inventory.REV),
                ])
        rows = data["proton_components"]
        self.assertEqual([r["source"] for r in rows], ["fonts", "fonts/liberation-fonts", "README.md", "patches"])
        self.assertEqual((rows[1]["scope"], rows[1]["kind"], rows[1]["object"]), ("nested", "gitlink", "b"))
        self.assertEqual(rows[1]["upstream"], "https://example.org/fonts")
        patches = data["proton_patches"]
        self.assertEqual([r["marker"] for r in patches], ["disabled", "pending", ""])
        self.assertTrue(all(r["revision"] == inventory.REV and r["kind"] == "patch" for r in patches))

    def test_distinguishes_helpers_and_fex_platforms(self):
        for path, kind, status in (
            ("fex/apply.sh", "script", "compilación"),
            ("fex/release", "config", "datos"),
            ("fex/rpmalloc/0001-build.patch", "patch", "compilación"),
            ("fex/0042-strings.patch", "patch", "revisar"),
            ("fex/0001-system.patch", "patch", "linux"),
            ("fex/0019-display.patch", "patch", "escritorio"),
            ("ge-video-rework/disabled/README.md", "docs", "referencia"),
            ("wine-mono/tests/sample.cs", "test", "referencia"),
            ("wine-mono/tests/generator.py", "test", "referencia"),
        ):
            with self.subTest(path=path):
                actual, info = inventory._patch(PurePosixPath("patches") / path)
                self.assertEqual((actual, info[1]), (kind, status))

    @unittest.skipUnless(os.environ.get("BLACK_PROTON_ROOT"), "set BLACK_PROTON_ROOT for the pinned Proton tree")
    def test_check_reviews_does_not_require_wine_fex_or_a_compiler(self):
        cli = Path(__file__).resolve().parents[1] / "inventory"
        with tempfile.TemporaryDirectory() as folder:
            argv = [sys.executable, str(cli), "--check-reviews",
                    "--proton", str(Path(os.environ["BLACK_PROTON_ROOT"]).resolve()),
                    "--fex", str(Path(folder) / "absent")]
            result = subprocess.run(argv, cwd=folder, check=True, capture_output=True, text=True,
                                    env={**os.environ, "CARGO": "absent", "CC": "absent"})
            self.assertIn(f"Validated 1090 reviews against Proton {inventory.REV}", result.stdout)
            self.assertEqual(list(Path(folder).iterdir()), [])

    @unittest.skipUnless(os.environ.get("BLACK_PROTON_ROOT"), "set BLACK_PROTON_ROOT for the pinned Proton tree")
    def test_pinned_inventory(self):
        data = inventory.collect(Path(os.environ["BLACK_PROTON_ROOT"]))
        components, patches = data["proton_components"], data["proton_patches"]
        root = Path(__file__).resolve().parents[2]
        with (root / "docs/inventory/proton-review.tsv").open(encoding="utf-8") as stream:
            inventory.attach_reviews(patches, csv.DictReader(stream, delimiter="\t"), root)
        self.assertEqual(sum(bool(row["state"]) for row in patches), 1090)
        self.assertEqual(Counter((r["scope"], r["kind"]) for r in components),
                         {("root", "gitlink"): 34, ("nested", "gitlink"): 11,
                          ("root", "tree"): 19, ("root", "blob"): 29})
        self.assertEqual(Counter(r["kind"] for r in patches),
                         {"patch": 1090, "script": 5, "test": 5, "docs": 4, "config": 3})
        self.assertEqual(Counter(r["marker"] for r in patches if r["kind"] == "patch"),
                         {"disabled": 9, "pending": 143, "": 938})
        self.assertEqual(next(r["object"] for r in components if r["source"] == "FEX"),
                         "89de358992ff7d14a789010f320d067866d9697d")
        rows = components + patches
        self.assertEqual(len({r["source"] for r in rows}), len(rows))
        for row in rows:
            self.assertTrue(row["family"] and row["detail"] and row["status"])
            self.assertEqual(row["kind"] == "gitlink", bool(row["upstream"]))
            self.assertRegex(row["object"], "^[a-f0-9]{40}$")
            self.assertTrue(all(isinstance(v, str) for v in row.values()))


if __name__ == "__main__":
    unittest.main()
