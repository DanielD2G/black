import contextlib
import io
import os
from pathlib import Path
import runpy
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch


TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
check = runpy.run_path(str(TOOLS / "check-imports"))
sys.path.pop(0)


class ImportReport(unittest.TestCase):
    def test_replay_tracks_handles_and_deduplicates_full_and_short_logs(self):
        with tempfile.TemporaryDirectory() as directory:
            log = Path(directory) / "trace.log"
            log.write_text(
                'module "MSVCRT" handle=0x10\n'
                'module "C:\\\\bin\\\\Other.DLL" handle=0x20\n'
                'lookup "vsprintf" module=0x10\n'
                'lookup "#7" module=0x20\n'
                'compat missing import msvcrt.dll!vsprintf tid=1 ip=0xabc error=127 source=GetProcAddress\n'
                'compat missing import other.dll!Call tid=2 ip=0xdef error=127 source=IAT\n'
                'module "Next" handle=0x20\n'
                'lookup "Call" module=0x20\n')
            self.assertEqual(check["trace_requests"](log), {
                ("lookup", "msvcrt.dll!vsprintf"), ("lookup", "other.dll!#7"),
                ("iat", "other.dll!Call"), ("lookup", "next.dll!Call")})
            log.write_text('lookup "unknown" module=0x10\n')
            with contextlib.redirect_stderr(io.StringIO()), self.assertRaises(ValueError):
                check["trace_requests"](log)

    def test_both_crt_modes_run_and_failures_are_not_masked(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            args = ["check-imports", "--binary", "example", "--static-only",
                    "--wine", directory, "--require", "MSVCRT!vsprintf", "unit.exe"]
            with (patch.dict(check["main"].__globals__, ROOT=root),
                  patch.object(sys, "argv", args),
                  patch.dict(os.environ, BLACK_NATIVE_CRT="0", BLACK_LOG="1"),
                  patch("subprocess.run") as run,
                  contextlib.redirect_stdout(io.StringIO()),
                  contextlib.redirect_stderr(io.StringIO())):
                for statuses in [("missing", "builtin"), ("builtin", "missing")]:
                    run.reset_mock()
                    run.side_effect = [
                        SimpleNamespace(stdout=f"audit\t2\nfile\t0\nrequired\t{status}\t"
                                               "msvcrt.dll\tmsvcrt.dll!vsprintf\t-\n")
                        for status in statuses]
                    self.assertEqual(check["main"](), 1)
                    self.assertEqual([call.kwargs["env"].get("BLACK_NATIVE_CRT")
                                      for call in run.call_args_list], [None, "0"])
                    for call in run.call_args_list:
                        self.assertNotIn("BLACK_LOG", call.kwargs["env"])
                        self.assertEqual(call.kwargs["input"], "required\tmsvcrt.dll!vsprintf\n")
                run.side_effect = [SimpleNamespace(stdout="file\t0\n")]
                with self.assertRaisesRegex(ValueError, "incompatible"):
                    check["main"]()

    def test_optional_library_calls_are_counted_separately(self):
        lines = ["file\t0", "library\tmissing\tLoadLibraryExW\tOptional.DLL\t0x1234",
                 "library\tmissing\tLoadLibraryA\toptional\t0x2345",
                 "library\thandle\tLoadLibraryW\tkernel32.dll\t0x3456"]
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            self.assertEqual(check["report"](lines, [Path("unit.exe")], {}, {}, True), 0)
        self.assertIn('api=LoadLibraryExW request="Optional.DLL" file=unit.exe call_rva=0x1234', out.getvalue())
        self.assertIn("total library calls=3 missing=2 unique_missing=1", out.getvalue())
        self.assertIn("total high imports=0 missing=0", out.getvalue())
        self.assertNotIn("kernel32.dll", out.getvalue())

    def test_wine_shared_source_uses_declared_parent_files(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "dlls"
            crt, shared = root / "ucrt", root / "crt"
            crt.mkdir(parents=True)
            shared.mkdir()
            (crt / "Makefile.in").write_text("PARENTSRC = ../crt\nSOURCES = \\\n  file.c\n")
            (shared / "file.c").write_text("/* shared */\nFILE* CDECL _fdopen(int f)\n{\n}\n")
            (shared / "other.c").write_text("void Unrelated(void) {}\n")
            self.assertEqual(check["definitions"](crt), {"_fdopen": "dlls/crt/file.c:2"})

    def test_ordinal_alias_forward_and_import_reference(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            for dll, spec in {
                "front": "1 stdcall -noname Entry() middle.Lookup\n@ stdcall -import Query()",
                "middle": "@ stdcall Lookup() middle.Query\n@ stdcall Query() actual",
            }.items():
                folder = root / "dlls" / dll
                folder.mkdir(parents=True)
                (folder / "Makefile.in").write_text(f"MODULE = {dll}.dll\nIMPORTS = middle\n")
                (folder / (dll + ".spec")).write_text(spec)
            (folder / "entry.c").write_text("int WINAPI actual(void)\n{ return 1; }\n")
            exports, _ = check["wine_exports"](root)
            self.assertNotIn(("front.dll", "Entry"), exports)
            for op in ("#1", "Query"):
                self.assertEqual(check["implementation"](exports, ("front.dll", op)),
                                 "dlls/middle/entry.c:1")

    def test_possible_only_does_not_fail_and_stubs_are_gaps(self):
        for mode, status, expected in [
            ("static", "forward", 0), ("static", "stub", 1),
            ("delay", "missing", 1), ("delay", "session", 0),
            ("lookup", "missing", 0), ("iat", "missing", 1),
            ("high-ascii", "missing", 1), ("possible-utf16", "missing", 0),
        ]:
            out = io.StringIO()
            lines = ["file\t0", f"{mode}\t{status}\tx.dll\tx.dll!Probe\t-"]
            with contextlib.redirect_stdout(out):
                code = check["report"](lines, [Path("unit.exe")], {}, {}, False)
            self.assertEqual(code, expected)
            self.assertIn("x.dll!Probe", out.getvalue())
