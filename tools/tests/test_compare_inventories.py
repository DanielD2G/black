from contextlib import redirect_stdout
import hashlib
from io import StringIO
import json
from pathlib import Path
import runpy
import tempfile
import unittest
import zipfile


compare = runpy.run_path(str(Path(__file__).resolve().parents[1] / "compare-inventories"))["compare"]


class InventoryDiff(unittest.TestCase):
    def snapshot(self, name, cpu="1101", api="one.dll", rev="a", bad=False, dll="m.dll", result="passed"):
        path = Path(self.directory.name) / name
        tables = {
            "cpu": f"code\tstatus\treview\temitted_hex\tvm_hex\nADC\temitted\t\t{cpu}\t\n",
            "wine_apisets": f"contract\tpresent\n{api}\t1\n",
            "fex_asm": f"file\tresult\none.asm\t{result}\n",
            "black_calls": f"module\tsymbol\toutcome\tprobes\n{dll}\tFoo\tnegative\tp,q\n",
        }
        manifest = dict(proton=rev, wine="b", wine_archive_sha256="c", black_fex="d", proton_fex="e", tables={})
        with zipfile.ZipFile(path, "w") as z:
            for key, data in tables.items():
                z.writestr(key + ".tsv", data)
                manifest["tables"][key] = {"sha256": "bad" if bad else hashlib.sha256(data.encode()).hexdigest()}
            z.writestr("manifest.json", json.dumps(manifest))
        return path

    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)

    def test_completion_does_not_substitute_for_a_register_result(self):
        out = StringIO()
        with redirect_stdout(out):
            self.assertEqual(compare(self.snapshot("old"), self.snapshot("smoke", result="completed")), 1)
            smoke = self.snapshot("smoke", result="completed")
            self.assertEqual(compare(smoke, self.snapshot("lost", result="not_run")), 1)
            self.assertEqual(compare(smoke, self.snapshot("promoted")), 0)
        self.assertIn("lost\tfex_passed\tone.asm", out.getvalue())
        self.assertIn("lost\tfex_completed\tone.asm", out.getvalue())

    def test_replacement_is_a_loss_even_if_more_samples_pass(self):
        original = self.snapshot("old")
        out = StringIO()
        with redirect_stdout(out):
            self.assertEqual(compare(original, self.snapshot("more", cpu="1101 1102")), 0)
            self.assertEqual(compare(original, self.snapshot("changed", cpu="1103 1102", api="two.dll")), 2)
        self.assertIn("lost\taccepted_encodings\tADC\t1101", out.getvalue())
        self.assertIn("lost\tapi_sets_present\tone.dll", out.getvalue())

    def test_compare_rejects_other_pins_and_bad_digests(self):
        original = self.snapshot("old")
        with self.assertRaisesRegex(ValueError, "reference revisions"):
            compare(original, self.snapshot("other", rev="other"))
        with self.assertRaisesRegex(ValueError, "digest"):
            compare(original, self.snapshot("damaged", bad=True))

    def test_redirect_requires_review(self):
        out = StringIO()
        with redirect_stdout(out):
            self.assertEqual(compare(self.snapshot("old"), self.snapshot("new", dll="b.dll")), 2)
        self.assertIn("possible_redirect\tm.dll\tFoo\tnegative\tp\tb.dll", out.getvalue())
