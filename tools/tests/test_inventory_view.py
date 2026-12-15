import base64
import gzip
import json
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from inventory_view import render

sys.path.pop(0)


class InventoryView(unittest.TestCase):
    def unpack(self, page):
        payload = page.split('id="inventory">', 1)[1].split("</script>", 1)[0]
        tables = {}
        for key, count, data in json.loads(payload):
            compressed = base64.b64decode(data, validate=True)
            self.assertEqual(compressed[4:8], bytes(4))
            columns, rows = json.loads(gzip.decompress(compressed))
            self.assertEqual(count, len(rows))
            tables[key] = columns, rows
        return tables

    def test_payload_is_deterministic_and_preserves_sparse_rows(self):
        tables = {
            "pruebas": [{"símbolo": "á\t😀\n", "n": 0}, {"n": 3, "flag": False}],
            "empty": [],
        }
        page = render(tables)
        self.assertEqual(page, render(tables))
        self.assertEqual(self.unpack(page), {
            "pruebas": (["símbolo", "n", "flag"], [["á\t😀\n", 0, None], [None, 3, False]]),
            "empty": ([], []),
        })
        self.assertEqual(self.unpack(render({})), {})

    def test_table_names_headers_and_values_are_data(self):
        tag = "</script><script>alert(1)</script>"
        page = render({tag: [{tag: tag}]})
        self.assertNotIn(tag, page)
        self.assertNotIn("innerHTML", page)
        self.assertEqual(self.unpack(page), {tag: ([tag], [[tag]])})
