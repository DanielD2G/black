"""Keep the downloadable inventory internally consistent without requiring reference clones."""
import base64
import csv
import gzip
import hashlib
import io
import json
from pathlib import Path
import unittest
import zipfile


SNAPSHOT = Path(__file__).resolve().parents[2] / "docs/inventory/black-inventory.zip"


class SnapshotTests(unittest.TestCase):
    def test_published_reviews_match_pinned_sources_and_cover_selected_patches(self):
        with zipfile.ZipFile(SNAPSHOT) as archive:
            data = archive.read("proton_patches.tsv").decode()
        patches = list(csv.DictReader(io.StringIO(data), delimiter="\t"))
        selected = [r for r in patches if r["kind"] == "patch"]
        with SNAPSHOT.with_name("proton-review.tsv").open(encoding="utf-8") as stream:
            reviews = csv.DictReader(stream, delimiter="\t")
            self.assertEqual([{k: row[k] for k in reviews.fieldnames} for row in selected], list(reviews))
        self.assertEqual(sum(bool(r["state"]) for r in patches), len(selected))
        self.assertEqual(len(selected), 1090)

    def test_html_matches_manifest_and_all_tables(self):
        with zipfile.ZipFile(SNAPSHOT) as archive:
            manifest = json.loads(archive.read("manifest.json"))
            html = archive.read("index.html").decode()
            payload = json.loads(html.split('id="inventory">', 1)[1].split("</script>", 1)[0])
            self.assertEqual([name for name, _, _ in payload], list(manifest["tables"]))
            for name, count, packed in payload:
                with self.subTest(table=name):
                    data = archive.read(name + ".tsv")
                    info = manifest["tables"][name]
                    self.assertEqual(hashlib.sha256(data).hexdigest(), info["sha256"])
                    self.assertEqual(count, info["rows"])
                    columns, rows = json.loads(gzip.decompress(base64.b64decode(packed, validate=True)))
                    self.assertEqual(len(rows), count)
                    stream = csv.reader(io.StringIO(data.decode()), delimiter="\t")
                    self.assertEqual(next(stream), columns)
                    for row, record in zip(rows, stream, strict=True):
                        if [str(x) for x in row] != record:
                            self.fail(f"HTML/TSV mismatch in {name} for {record[0]}")

    def test_cpu_samples_and_reference_pins(self):
        with zipfile.ZipFile(SNAPSHOT) as archive:
            def records(name):
                return csv.DictReader(io.StringIO(archive.read(name + ".tsv").decode()), delimiter="\t")

            manifest = json.loads(archive.read("manifest.json"))
            pins = {row["source"]: row["object"] for row in records("proton_components")}
            self.assertEqual(pins["FEX"], manifest["proton_fex"])
            self.assertEqual(pins["wine"], manifest["wine"])
            for row in records("cpu"):
                samples = []
                for status in ("emitted", "vm", "rejected"):
                    values = row[status + "_hex"].split()
                    self.assertEqual(len(values), int(row[status]))
                    self.assertTrue(all(0 < len(bytes.fromhex(value)) <= 15 for value in values))
                    samples.extend(values)
                self.assertEqual(len(set(samples)), int(row["samples"]))
                self.assertEqual(len(samples), int(row["samples"]))
