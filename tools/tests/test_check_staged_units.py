import contextlib
import hashlib
import importlib.machinery
import importlib.util
import io
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock

loader = importlib.machinery.SourceFileLoader("staged_units", str(Path(__file__).resolve().parents[1] / "check-staged"))
spec = importlib.util.spec_from_loader(loader.name, loader)
staged = importlib.util.module_from_spec(spec)
loader.exec_module(staged)


def recipe(name, source="a.c", flag="-DBLACK=1"):
    output = f"target/{name}.exe"
    return b"\0".join(os.fsencode(arg) for arg in (
        "x86_64-w64-mingw32-gcc", "-O2", "-fno-tree-vectorize", "-nostdlib",
        "-o", output, "-MMD", "-MF", f"target/{name}.d", "-MT", output,
        flag, "-Itarget", f"probes/{source}", "-ld3d11", ""))


class PeUnits(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.local = self.root / "private"
        self.local.mkdir()
        self.out = self.root / "target"
        for sub in ["probes", "tools", "target/dxil"]:
            (self.root / sub).mkdir(parents=True)
        (self.root / "tools/build-probe").write_text("set -eu\nbuild a probes/a.c\n")
        (self.root / "probes/a.c").write_text('#include "outer.h"\n')
        (self.root / "probes/b.c").write_text("void entry(void) {}\n")
        (self.root / "probes/outer.h").write_text('#include "dxil/inner.h"\n')
        (self.out / "dxil/inner.h").write_text("#define TEST 1\n")
        self.records = {"a": recipe("a"), "b": recipe("b", "b.c")}
        self.enterContext(contextlib.redirect_stdout(io.StringIO()))

    def select(self, compiler=b"compiler"):
        for path in self.out.glob("*.exe"):
            path.unlink()
        units = staged.PeUnits(self.root, self.local, compiler)
        plan = b"".join(record + b"\0" for record in self.records.values())
        with mock.patch.object(staged.subprocess, "check_output", return_value=plan):
            commands = units.commands({})
        return units, commands

    def seed(self, dep="probes/outer.h \\\n target/dxil/inner.h"):
        units, commands = self.select()
        self.assertEqual(commands[0][3:], ("a", "b"))
        for name, source in [("a", f"probes/a.c {dep}"), ("b", "probes/b.c")]:
            (self.out / f"{name}.exe").write_bytes(name.encode())
            (self.out / f"{name}.argv").write_bytes(self.records[name])
            (self.out / f"{name}.d").write_text(f"target/{name}.exe: {source}\n")
        self.assertTrue(units.complete())
        units.publish()
        return units

    def test_add_change_remove_and_switch_flags_without_restoring_old_outputs(self):
        self.seed()
        self.assertEqual(self.select()[1], ())
        (self.root / "probes/c.c").write_text("int c;\n")
        with (self.root / "tools/build-probe").open("a") as f:
            f.write("build c -DTEST=2 probes/c.c\n")
        self.records["c"] = recipe("c", "c.c")
        self.assertEqual(self.select()[1][0][3:], ("c",))
        del self.records["c"]
        self.records["b"] = recipe("b", "b.c", "-DBLACK=2")
        self.assertEqual(self.select()[1][0][3:], ("b",))
        self.assertEqual({p.name for p in self.out.glob("*.exe")}, {"a.exe"})
        self.assertEqual((self.out / "a.exe").read_bytes(), b"a")
        (self.root / "probes/a.c").write_text("int other;\n")
        self.assertEqual(self.select()[1][0][3:], ("a", "b"))

    def test_invalidate_toolchain_driver_shared_headers_and_shadowing(self):
        units = self.seed()
        self.assertEqual(self.select(b"other")[1][0][3:], ("a", "b"))
        for name in ["target/dxil/other.h", "tools/build-probe"]:
            path = self.root / name
            saved = path.read_bytes() if path.exists() else None
            path.write_text("changed\n")
            self.assertEqual(self.select()[1][0][3:], ("a", "b"), name)
            if saved is None:
                path.unlink()
            else:
                path.write_bytes(saved)
        self.assertEqual(self.select()[1], ())
        self.assertTrue(units.complete())
        (self.out / "extra.exe").touch()
        self.assertFalse(units.complete())
        (self.out / "extra.exe").unlink()
        (self.out / "dxil/inner.h").write_text("changed\n")
        self.assertFalse(units.complete())

    def test_resource_and_export_edits_rebuild_consumers_only(self):
        rc = self.root / "probes/image.rc"
        exports = self.root / "probes/stub.def"
        rc.write_text("1 RCDATA { 1 }")
        exports.write_text("EXPORTS\none\n")
        original = self.seed()
        self.records["image"] = recipe("image", flag="target/image.o")
        self.records["api"] = recipe("api", flag="target/libstub.a")
        for path in (rc, exports):
            path.write_text("changed")
            self.assertEqual(self.select()[1][0][3:], ("image", "api"))
            self.assertFalse(original.complete())
        (self.root / "probes/b.c").write_text('#include "image.rc"\n')
        self.assertEqual(self.select()[1][0][3:], ("b", "image", "api"))

    def test_shader_changes_reuse_only_probes_independent_of_generated_headers(self):
        self.records["b"] = self.records["b"].replace(b"-Itarget\0", b"")
        units = self.seed()
        for name in ("target/dxil/inner.h", "target/shaders.h"):
            path = self.root / name
            path.parent.mkdir(exist_ok=True)
            path.write_text("changed\n")
            self.assertEqual(self.select()[1][0][3:], ("a",), name)
            self.assertFalse(units.complete())
        (self.root / "probes/outer.h").write_text("changed\n")
        self.assertEqual(self.select()[1][0][3:], ("a",))

    def test_new_probe_header_preserves_unrelated_hits_and_detects_shadowing(self):
        self.records["b"] = self.records["b"].replace(b"-Itarget\0", b"")
        (self.root / "probes/b.c").write_text('#include "windows.h"\n')
        units = self.seed()
        (self.root / "probes/new.h").write_text("#define NEW 1\n")
        self.assertEqual(self.select()[1], ())
        self.assertFalse(units.complete())
        (self.root / "probes/windows.h").write_text("#define WINDOWS 1\n")
        self.assertEqual(self.select()[1][0][3:], ("b",))
        (self.root / "probes/dxil").mkdir()
        (self.root / "probes/dxil/inner.h").write_text("#define TEST 2\n")
        self.assertEqual(self.select()[1][0][3:], ("a", "b"))

    def test_transitive_local_headers_with_cycle_and_no_include_path(self):
        self.records["a"] = self.records["a"].replace(b"-Itarget\0", b"")
        (self.root / "probes/outer.h").write_text('#include "inner.h"\n')
        inner = self.root / "probes/inner.h"
        inner.write_text('#include "outer.h"\n')
        self.seed(dep="probes/outer.h probes/inner.h")
        self.assertEqual(self.select()[1], ())
        inner.write_text("#define TEST 1\n")
        self.assertEqual(self.select()[1][0][3:], ("a",))
        inner.unlink()
        self.assertEqual(self.select()[1][0][3:], ("a",))

    def test_a_header_with_assembler_excludes_only_the_probes_that_reach_it(self):
        (self.root / "probes/outer.h").write_text('__asm__(".globl _f");\n')
        self.seed()
        self.assertEqual(self.select()[1][0][3:], ("a",))

    def test_programs_of_the_32_bit_compiler_are_always_built(self):
        self.records["b"] = self.records["b"].replace(b"x86_64", b"i686")
        self.seed()
        self.assertEqual(self.select()[1][0][3:], ("b",))

    def test_unpredicted_local_dependency_prevents_publication(self):
        (self.root / "probes/extra.h").write_text("#define EXTRA 1\n")
        self.seed(dep="probes/extra.h")
        self.assertEqual(self.select()[1][0][3:], ("a",))

    def test_standalone_rejects_unexpected_generated_header_dependency(self):
        self.records["a"] = self.records["a"].replace(b"-Itarget\0", b"")
        self.seed()
        self.assertEqual(self.select()[1][0][3:], ("a",))

    def test_unchanged_generated_outputs_reuse_units_but_mid_build_changes_fail(self):
        units = self.seed()
        for name in ("probes/shaders.py", "probes/validate_shaders.rs", "probes/dxil/generate.py"):
            path = self.root / name
            path.parent.mkdir(exist_ok=True)
            path.write_text("changed\n")
            self.assertEqual(self.select()[1], ())
            self.assertFalse(units.complete())

    def test_only_transitive_consumers_rebuild_with_identical_search_paths(self):
        (self.out / "shaders.h").write_text("#define VALUE 1\n")
        (self.root / "probes/b.c").write_text('#if 1\n#include "sha\\\nders.h"\n#endif\n')
        self.seed()
        (self.out / "dxil/inner.h").write_text("#define TEST 2\n")
        self.assertEqual(self.select()[1][0][3:], ("a",))
        (self.out / "dxil/inner.h").write_text("#define TEST 1\n")
        (self.out / "shaders.h").write_text("#define VALUE 2\n")
        self.assertEqual(self.select()[1][0][3:], ("b",))

    def test_unpredicted_generated_dependency_prevents_publication(self):
        (self.out / "extra.h").write_text("#define EXTRA 1\n")
        self.seed(dep="target/extra.h")
        self.assertEqual(self.select()[1][0][3:], ("a",))

    def test_unhashed_dependency_excludes_the_affected_unit(self):
        self.seed(dep="probes/b.c")
        self.assertEqual(self.select()[1][0][3:], ("a",))

    def test_unexpected_actual_command_or_linked_record_prevents_publication(self):
        units = self.seed()
        arg = self.out / "a.argv"
        arg.write_bytes(b"not the planned invocation")
        self.assertFalse(units.complete())
        arg.unlink()
        (self.out / "substitute").write_bytes(self.records["a"])
        arg.symlink_to(self.out / "substitute")
        self.assertFalse(units.complete())

    def test_unsupported_compilation_and_ambiguous_plans_fail_closed(self):
        for src in (b"__has_include", b"__ha\\\ns_include", b".incbin", b"__asm__",
                    b"#include SELECT_HEADER", b"#include_next <file.h>", b"__DATE__",
                    b'#/**/include "file.h"', b'#include/**/"file.h"'):
            self.assertFalse(staged.PeUnits.simple(src), src)
        self.records["a"] = recipe("a", flag="-include@extra")
        self.assertNotIn("a", self.select()[0].pending)
        for bad in ["../bad", "A", "a", "bad/sub"]:
            self.records["b"] = recipe(bad)
            self.assertEqual(self.select()[1], staged.SUITES["pe"])

    def test_corrupt_or_linked_unit_is_rebuilt_without_discarding_other_hits(self):
        self.seed()
        stored, = self.local.glob("pe-units-v1/*/a.exe")
        self.assertEqual(self.select()[1], ())
        self.assertFalse(stored.samefile(self.out / "a.exe"))
        stored.write_bytes(b"tampered")
        self.assertEqual(self.select()[1][0][3:], ("a",))
        stored.unlink()
        stored.symlink_to(self.root / "probes/a.c")
        self.assertEqual(self.select()[1][0][3:], ("a",))
        self.assertFalse((self.out / "a.exe").exists())

    def test_full_suite_and_stable_snapshot_required_before_publication(self):
        for passed, stable, tree in [(False, True, "a"), (True, False, "a"), (True, True, "b"),
                                     (True, True, "a")]:
            with (mock.patch.object(staged, "ROOT", self.root),
                  mock.patch.object(staged, "git", side_effect=["a", "", "", tree]),
                  mock.patch.object(staged, "pe_key", side_effect=[b"a", b"a" if stable else b"b"]),
                  mock.patch.object(staged, "cache_pe", return_value=False) as cache,
                  mock.patch.object(staged, "PeUnits") as units,
                  mock.patch.object(staged, "verify", return_value=passed)):
                if tree != "a":
                    with self.assertRaisesRegex(SystemExit, "Index changed"):
                        staged.main(["--cache-pe-incremental"])
                else:
                    staged.main(["--cache-pe-incremental"])
                self.assertEqual(units.return_value.publish.called, passed and stable and tree == "a")
                self.assertEqual(cache.call_args_list[0].args[2], hashlib.sha256(b"incremental-v1\0a").digest())
