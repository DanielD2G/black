from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import inventory_wine as wine
sys.path.pop(0)


class WineInventory(unittest.TestCase):
    def test_presence_is_distinct_from_redirection_and_support(self):
        row = dict(host="unit.dll", black_host="unit.dll", contract="api-ms-unit.dll",
                   present="1", ntstatus="0x0")
        for changes, status in [
            ({}, "same_host"), ({"black_host": "kernelbase.dll"}, "other_host"),
            ({"black_host": row["contract"]}, "direct"), ({"present": "0"}, "not_reported"),
            ({"host": "", "present": "0"}, "wine_no_host"), ({"ntstatus": "0x1"}, "query_error"),
        ]:
            self.assertEqual(wine.compare_contract(row | changes), status)

    def test_scope_and_forwarders(self):
        cases = [
            ("42 stdcall -arch=win64 -private Open(ptr long) NTDLL.Target", "x64", "NTDLL.Target"),
            ("@ cdecl -arch=arm,x86_64 Alias() impl", "x64", ""),
            ("@ extern -arch=!i386 Datum target", "x64", ""),
            ("@ stub -arch=win64 Empty", "wine_stub", ""),
            ("@ stdcall -arch=win32 Narrow(ptr)", "other_arch", ""),
            ("2 stdcall -i386 Old()", "other_arch", ""),
            ("@ cdecl -arch=arm64ec Native()", "other_arch", ""),
        ]
        for line, wanted, target in cases:
            with self.subTest(line=line):
                _, kind, flags, _, dest = wine.declaration(line)
                self.assertEqual(wine.scope_for("unit.dll", "", flags, kind, False), wanted)
                self.assertEqual(dest, target)
        self.assertEqual(wine.scope_for("unit.dll", "", [], "cdecl", True), "fixture")
        self.assertEqual(wine.scope_for("unit.dll16", "", [], "cdecl", False), "legacy")
        self.assertEqual(wine.scope_for("winspool.drv", "", [], "stdcall", False), "x64")
        self.assertEqual(wine.scope_for("unit.sys", "", [], "stdcall", False), "driver")
        with self.assertRaises(ValueError):
            wine.declaration("@ future ???")

    def test_distinguish_references_stops_and_positive_calls(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "src").mkdir()
            (root / "src/win.rs").write_text('''
("unit.dll", "Guarded" | "Another") => 0,
("other.dll", "Foreign") => 1,
("unit.dll" | "two.dll", f) => match f {
    "Nested" | "Also" if ok => true,
},
// "OnlyInTest"
#[cfg(test)]
mod tests {
    let _ = "OnlyInTest";
}
''')
            files = {
                "dlls/unit/Makefile.in": "MODULE = unit.dll",
                "dlls/unit/unit.spec": """
@ stdcall Guarded()
@ stdcall Foreign()
@ stdcall Nested()
@ stdcall OnlyInTest()
@ stdcall Stop()
@ stdcall Both()
23 stdcall -noname Ordinal()
@ stub Empty
apiset api-ms-test = unit.dll
""",
                "dlls/empty/Makefile.in": "MODULE = empty.dll",
                "server/protocol.def": "@REQ(init)\n@REQ(shutdown)",
                "include/example.idl": "// interface Comment {\ninterface Item : IBase {\n};",
            }
            calls = [dict(module="unit.dll", symbol=name, outcome=kind, probes="example")
                     for name, kind in (("Stop", "negative"), ("Both", "positive"),
                                        ("Both", "negative"), ("#23", "positive"))]
            tables = wine.collect(files, calls, root)
            rows = {r["symbol"]: r for r in tables["wine_exports"]}
            self.assertEqual(rows["Guarded"]["status"], "qualified")
            self.assertEqual(rows["Nested"]["status"], "qualified")
            self.assertEqual(rows["Foreign"]["status"], "name_only")
            self.assertEqual(rows["OnlyInTest"]["status"], "unmatched")
            self.assertEqual(rows["Stop"]["status"], "expected_stop")
            self.assertEqual(rows["Both"]["status"], "observed")
            self.assertEqual(rows["Ordinal"]["status"], "observed")
            self.assertEqual(rows["Empty"]["scope"], "wine_stub")
            self.assertEqual([r["x64"] for r in tables["wine_modules"]], [7, 0])
            self.assertEqual(tables["wine_apisets"][0]["host"], "unit.dll")
            self.assertEqual(len(tables["wine_server"]), 2)
            self.assertEqual([r["name"] for r in tables["wine_idl"]], ["Item"])

    def test_corrupt_archive_rejected_before_parsing(self):
        with tempfile.TemporaryDirectory() as folder:
            path = Path(folder) / "wrong.tar.gz"
            path.write_bytes(b"invalid")
            with self.assertRaisesRegex(ValueError, "unexpected Wine archive"):
                wine.sources(path)
