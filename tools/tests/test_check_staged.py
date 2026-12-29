import contextlib
import hashlib
import importlib.machinery
import importlib.util
import io
import os
from pathlib import Path
import tempfile
import threading
import unittest
from unittest import mock

loader = importlib.machinery.SourceFileLoader("check_staged", str(Path(__file__).resolve().parents[1] / "check-staged"))
staged = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(staged)


class NativeProbeTests(unittest.TestCase):
    def test_each_source_is_compiled_then_run(self):
        commands = list(staged.native_probes())
        self.assertIn("target/test-screen-frames", commands)
        for build, run in zip(commands[::2], commands[1::2], strict=True):
            self.assertTrue(build.endswith(" -o " + run))
            self.assertTrue((staged.ROOT / build.split()[-3]).is_file())

    def test_native_list_rejects_duplicates_and_arguments(self):
        for invalid in ["", "probe\nprobe\n", "foo -h", "../probe"]:
            with mock.patch.object(Path, "read_text", return_value=invalid), self.assertRaises(ValueError):
                list(staged.native_probes())


class CheckStaged(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.output = io.StringIO()

    def run_check(self, args, passed=True, end="abc"):
        with (mock.patch.object(staged, "ROOT", self.root),
              mock.patch.object(staged, "git", side_effect=["abc", "", "", end]),
              mock.patch.object(staged, "SUITES", {"test": ()}),
              mock.patch.object(staged, "run_suite", return_value=passed),
              contextlib.redirect_stdout(self.output)):
            return staged.main(args)

    def test_patch_stack_verifies_exact_combination_without_touching_checkout(self):
        with mock.patch.object(staged, "ROOT", self.root):
            staged.git("init", "-q")
            original = self.root / "source"
            original.write_text("zero\n")
            staged.git("add", "source")
            original.write_text("local edit\n")
            base = staged.git("write-tree")
            patches = []
            for a, b in [("zero", "one"), ("one", "two")]:
                p = self.root / f"{b}.patch"
                p.write_text(f"--- a/source\n+++ b/source\n@@ -1 +1 @@\n-{a}\n+{b}\n")
                patches.extend(["--patch", str(p)])

            def verify(workspace, *_):
                self.assertEqual((workspace / "source").read_text(), "two\n")
                return True

            with (mock.patch.object(staged, "verify", side_effect=verify) as run,
                  contextlib.redirect_stdout(self.output)):
                self.assertEqual(staged.main(["--keep", *patches]), 0)
                with self.assertRaisesRegex(SystemExit, "Patch 2 failed"):
                    staged.main([*patches[:2], *patches[:2]])
                run.assert_called_once()
            self.assertIn("files=1 overlap=[]", self.output.getvalue())
            self.assertIn("files=1 overlap=[1]", self.output.getvalue())
            ws, = (self.root / "target").glob("verify-*")
            candidate = (ws / ".verified-tree").read_text().strip()
            self.assertIn(f"candidate tree={candidate}", self.output.getvalue())
            self.assertEqual(staged.git("show", f"{candidate}:source"), "two")
            self.assertEqual(staged.git("write-tree"), base)
            self.assertEqual(original.read_text(), "local edit\n")

    def test_only_repeated_rust_files_trigger_early_lints(self):
        for first, second, expected in [("a.rs", "a.rs", True), ("a.rs", "b.rs", False),
                                        ("a.c", "a.c", False)]:
            with self.subTest(first=first, second=second), contextlib.redirect_stdout(self.output):
                patch = self.root / "test.patch"
                patch.write_bytes(b"input")
                changes = ["", "abc", first + "\0", "", "def", second + "\0"]
                with mock.patch.object(staged, "git", side_effect=changes):
                    self.assertEqual(staged.patch_stack({}, "base", [patch, patch]), ("def", expected))

    def test_shared_rust_checks_before_pe_or_release_builds(self):
        platforms = ("mac", "lab", "android")
        for failure in (None, "mac-lint", "android-lint", "lab-lint"):
            units = mock.Mock()
            units.commands.return_value = staged.SUITES["pe"]
            with self.subTest(failure=failure), mock.patch.object(
                    staged, "run_suite", side_effect=lambda name, *_: name != failure) as run:
                self.assertEqual(staged.verify(self.root, {}, units=units, shared_rust=True),
                                 failure is None)
                calls = [(call.args[0], call.args[1]) for call in run.call_args_list]
                self.assertCountEqual(calls[:3], [(p + "-lint", staged.SUITES[p][:1]) for p in platforms])
                if failure:
                    units.commands.assert_not_called()
                    self.assertEqual(len(calls), 3)
                else:
                    units.commands.assert_called_once()
                    for p in platforms:
                        self.assertIn((p, staged.SUITES[p][1:]), calls[3:])
                    self.assertIn(("pe", staged.SUITES["pe"]), calls[3:])

    def test_partial_results_require_exact_names_counts_and_exit_status(self):
        files = [Path("a.dxbc"), Path("b.dxbc")]
        rejected = 'shader 1\nshader 1 rejected: operation "a.dxbc"\nshader 2\n'
        summary = "D3D11 shaders validated=1/2\n"
        def accepted(log, code=1):
            return staged.capture_results(mock.Mock(stdout=log, returncode=code), files, "D3D11", "shader")

        self.assertEqual(accepted(rejected + summary), ({"b.dxbc"}, {"a.dxbc": "operation"}))
        for log in (rejected, rejected + summary * 2, rejected.replace("a.dxbc", "b.dxbc") + summary,
                    rejected.replace("operation", "invalid generated SPIR-V") + summary,
                    rejected.replace("shader 2", "shader 1") + summary, rejected + summary.replace("1/", "2/")):
            with self.assertRaises(ValueError):
                accepted(log)
        for code in (0, 2, -9):
            with self.assertRaises(ValueError):
                accepted(rejected + summary, code)

    def test_pipeline_requires_complete_identities_and_consistent_status(self):
        records = ("lines=[2, 3] state=1 repeats=2 accepted targets=1\n"
                   "lines=[1] state=2 repeats=1 incomplete depth state\n"
                   "records=3 distinct=2 rejected=1\n")

        def check(log, code=1):
            return staged.accepted_pso(mock.Mock(stdout=log, returncode=code), 3)

        self.assertEqual(check(records), {2, 3})
        for src, dst in (("2, 3", "2, 2"), ("[1]", "[2]"), ("[1]", "[4]"), ("repeats=2", "repeats=1"),
                         ("state=1", "state=2"), ("rejected=1", ""), ("incomplete", "unknown")):
            with self.assertRaises(ValueError):
                check(records.replace(src, dst))
        for code in (0, 2, -9):
            with self.assertRaises(ValueError):
                check(records, code)

    def test_pipeline_rejects_loss_at_equal_count_even_if_sort_order_changes(self):
        trace = self.root / "trace"
        trace.write_text("ignored\ncompat pso12-v3 a\ncompat pso12-v4 b")
        base = self.root / "base"
        base.mkdir()

        def run(args, cwd, **kwargs):
            self.assertEqual(args[1].read_text(), "compat pso12-v3 a\ncompat pso12-v4 b\n")
            ids = [1, 2] if cwd == base else [2, 1]
            return mock.Mock(returncode=1, stdout=(
                f"lines=[{ids[0]}] state=1 repeats=1 accepted targets=1\n"
                f"lines=[{ids[1]}] state=2 repeats=1 rejected depth=1\n"
                "records=2 distinct=2 rejected=1\n"))

        with (mock.patch.object(staged.shutil, "copy"), mock.patch.object(staged.subprocess, "run", side_effect=run),
              contextlib.redirect_stdout(self.output)):
            self.assertFalse(staged.compare_pso(self.root, base, {}, [trace]))
        self.assertIn("gained=1 lost=1", self.output.getvalue())
        self.assertIn("FAIL D3D12 state records 1", self.output.getvalue())

    def test_diagnostic_shaders_are_compared_by_hash_but_not_required_for_replay(self):
        folder = self.root / "diagnostics12"
        folder.mkdir()
        workspace = self.root / "candidate"
        workspace.mkdir()
        path = folder / (hashlib.sha256(b"compute").hexdigest() + ".dxil")
        path.write_bytes(b"compute")
        with self.assertRaisesRegex(ValueError, "No private shader"):
            staged.replay_commands(self.root)

        def check(cmd, cwd, **kwargs):
            self.assertIn(cmd[1], ("--shader12", "--experimental12"))
            self.assertEqual(cmd, ["tools/check-embedded-shaders", cmd[1], path])
            if cwd == workspace:
                return mock.Mock(returncode=1, stdout=f'shader 1\nshader 1 rejected: failed "{path.name}"\n'
                                 'D3D12 shaders validated=0/1\n')
            return mock.Mock(returncode=0, stdout="shader 1\nD3D12 shaders validated=1/1\n")

        with (mock.patch.object(staged, "git", return_value="head"),
              mock.patch.object(staged.subprocess, "run", side_effect=check),
              contextlib.redirect_stdout(self.output)):
            self.assertFalse(staged.compare_captures(workspace, {}, [folder]))
        self.assertIn("FAIL DXIL regressions " + path.name, self.output.getvalue())
        path.write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "hash mismatch"):
            list(staged.captures(folder, ".dxil"))

    def test_experimental_dxil_compares_the_same_profile_and_reports_changed_errors(self):
        folder = self.root / "diagnostics12"
        folder.mkdir()
        workspace = self.root / "candidate"
        workspace.mkdir()
        for data in (b"first", b"second", b"third"):
            (folder / (hashlib.sha256(data).hexdigest() + ".dxil")).write_bytes(data)
        names = sorted(p.name for p in folder.iterdir())

        def run(cmd, cwd, **kwargs):
            errors = {1: "unhandled", 2: "unhandled", 3: "memory"}
            if cmd[1] == "--experimental12":
                del errors[2 if cwd == workspace else 1]
                if cwd == workspace:
                    errors[3] = "barrier"
            lines = []
            for i, name in enumerate(names, 1):
                lines.append(f"shader {i}")
                if i in errors:
                    lines.append(f'shader {i} rejected: {errors[i]} "{name}"')
            lines.append(f"D3D12 shaders validated={3 - len(errors)}/3")
            return mock.Mock(returncode=1, stdout="\n".join(lines))

        with (mock.patch.object(staged, "git", return_value="head"),
              mock.patch.object(staged.subprocess, "run", side_effect=run),
              contextlib.redirect_stdout(self.output)):
            self.assertFalse(staged.compare_captures(workspace, {}, [folder]))
        result = self.output.getvalue()
        self.assertIn("DXIL captures=3 before=0 after=0 gained=0 lost=0", result)
        self.assertIn("DXIL experimental captures=3 before=1 after=1 gained=1 lost=1", result)
        self.assertIn("FAIL DXIL experimental regressions " + names[0], result)
        self.assertIn(f"gained {names[1]} previously=unhandled", result)
        self.assertIn(f"still rejected {names[2]} before=memory after=barrier", result)

    def test_comparison_rejects_different_losses_at_equal_count(self):
        captures = self.root / "cases"
        captures.mkdir()
        workspace = self.root / "build"
        workspace.mkdir()
        for data in (b"x", b"y"):
            (captures / (hashlib.sha256(data).hexdigest() + ".pair")).write_bytes(data)
        names = sorted(p.name for p in captures.iterdir())

        def run(i):
            return mock.Mock(returncode=1, stdout="pair 1\npair 2\n"
                             f'pair {i+1} rejected: unsupported "{names[i]}"\nD3D12 pairs validated=1/2\n')

        def check(*args, cwd, **kwargs):
            return run(1 if cwd == workspace else baseline)
        baseline = 0
        with (mock.patch.object(staged, "git", return_value="head"),
              mock.patch.object(staged.subprocess, "run", side_effect=check),
              contextlib.redirect_stdout(self.output)):
            self.assertFalse(staged.compare_captures(workspace, {}, [captures]))
            baseline = 1
            self.assertTrue(staged.compare_captures(workspace, {}, [captures]))
        self.assertIn("gained=1 lost=1", self.output.getvalue())
        self.assertIn(names[1], self.output.getvalue())
        self.assertFalse(list(workspace.iterdir()))

    def test_early_diagnostic_survives_a_long_stream_of_successes(self):
        lines = ["returned 0x4\n", "FAIL normal exit=1 expected mips12=0x12015540\n"]
        lines.extend(f"PASS test{i}\n" for i in range(140))
        lines.append("FAIL end\n")
        detail = staged.failure_excerpt(lines)
        self.assertIn("returned 0x4\nFAIL normal exit=1 expected mips12", detail)
        self.assertNotIn("PASS test40\n", detail)
        self.assertEqual(detail.count("FAIL end\n"), 1)
        self.assertEqual(staged.failure_excerpt(lines[:2]), "".join(lines[:2]))

    def test_keep_uses_private_snapshot_and_shared_recovery_directory(self):
        self.assertEqual(self.run_check(["--keep"]), 0)
        workspace, = (self.root / "target").glob("verify-*")
        self.assertEqual(workspace.stat().st_mode & 0o077, 0)
        self.assertEqual((workspace / ".verified-tree").read_text().strip(), "abc")
        self.assertTrue((workspace / ".local").samefile(self.root / ".local"))
        self.assertIn(f"verified_workspace={workspace}", self.output.getvalue())

    def test_keep_isolates_aot_scratch_before_linking_recovery(self):
        def verify(workspace, *_):
            cycles = workspace / ".local/cycles"
            cycles.mkdir(parents=True)
            (cycles / "scratch").write_text("private")
            return True

        with mock.patch.object(staged, "verify", side_effect=verify):
            self.assertEqual(self.run_check(["--keep"]), 0)
        workspace, = (self.root / "target").glob("verify-*")
        self.assertEqual((workspace / ".suite-local/cycles/scratch").read_text(), "private")
        self.assertTrue((workspace / ".local").samefile(self.root / ".local"))
        self.assertFalse((self.root / ".local/cycles").exists())

    def test_legion_apk_builds_in_isolation_and_checks_both_results(self):
        key = self.root / ".local/black-display.keystore"
        key.parent.mkdir()
        suites = {"android": ("tools/android-build",)}
        with (mock.patch.object(staged, "ROOT", self.root),
              mock.patch.object(staged, "SUITES", suites),
              mock.patch.object(staged, "run_suite") as run,
              contextlib.redirect_stdout(self.output)):
            self.assertFalse(staged.verify(self.root, {}, legion_apk=True))
            run.assert_not_called()
            key.write_bytes(b"local")
            for fail in (None, "android", "legion-cli"):
                run.reset_mock()
                run.side_effect = lambda name, *_: name != fail
                self.assertEqual(staged.verify(self.root, {}, legion_apk=True), fail is None)
                commands = {call.args[0]: call.args[1] for call in run.call_args_list}
                self.assertEqual(commands["android"], ("tools/android-build",))
                self.assertEqual(commands["legion-cli"], (
                    "env BLACK_TEST_DISPLAY=1 tools/android-build",
                    ("env", "CARGO_TARGET_DIR=target/lab", "BLACK_PROBE_D3D12=1",
                     f"BLACK_DISPLAY_KEY={key}", "android/build", "--lab"),
                    ("tools/check-android-runtime", "target/display-lab-d3d12/Black.apk", "--cli",
                     "target/lab/aarch64-linux-android/release/black"),
                ))
            self.assertEqual(suites, {"android": ("tools/android-build",)})
            self.assertEqual(key.read_bytes(), b"local")

    def test_failures_and_changed_index_never_publish(self):
        self.assertEqual(self.run_check(["--keep"], passed=False), 1)
        with self.assertRaisesRegex(SystemExit, "Index changed"):
            self.run_check(["--keep"], end="xyz")
        self.assertFalse(list((self.root / "target").iterdir()))
        self.assertNotIn("verified_workspace=", self.output.getvalue())

    def test_probe_execution_depends_on_both_builds_and_only_runs_once(self):
        for failure in (None, "pe", "mac", "probes"):
            with self.subTest(failure=failure):
                builds = threading.Barrier(2, timeout=4)
                calls = []

                def run_suite(name, commands, root, env):
                    if name in ("mac", "pe"):
                        builds.wait()
                    if name == "probes":
                        self.assertIn("pe", calls)
                        self.assertIn("mac", calls)
                        self.assertEqual(commands, ("tools/mac-probes --reuse-pe", "tools/check-paths --reuse-mac"))
                    calls.append(name)
                    return name != failure

                with mock.patch.object(staged, "run_suite", side_effect=run_suite):
                    self.assertEqual(staged.verify(self.root, {}), failure is None)
                self.assertEqual(calls.count("probes"), int(failure not in ("pe", "mac")))

    def test_parallel_lanes_preserve_output_order_and_reject_failures(self):
        commands = tuple(("check", opt) for opt in ("slow", "fast", "last"))
        for failed in (None, "fast"):
            ready = threading.Event()

            def fake(command, **kwargs):
                opt = command[1]
                if opt == "slow":
                    self.assertTrue(ready.wait(3))
                if opt == "fast":
                    ready.set()
                return staged.subprocess.CompletedProcess(command, int(opt == failed), stdout=f"total={opt}\n")

            with mock.patch.object(staged.subprocess, "run", side_effect=fake), contextlib.redirect_stdout(self.output):
                self.assertEqual(staged.run_suite("lanes", commands, self.root, {}), failed is None)
            log = (self.root / "lanes.log").read_text()
            self.assertTrue(log.startswith("total=slow\ntotal=fast\n"))
            if failed:
                self.assertIn("FAIL lanes check fast", self.output.getvalue())
            else:
                self.assertTrue(log.endswith("total=last\n"))

    def test_lane_comparison_requires_the_new_cli_and_blocks_regressions(self):
        paths = (self.root / "FEX inputs", self.root / "old black")
        for failure in ("mac", "lanes", None):
            with self.subTest(failure=failure), mock.patch.object(
                    staged, "run_suite", side_effect=lambda name, *_: name != failure) as run:
                self.assertEqual(staged.verify(self.root, {}, compare_lanes=paths), failure is None)
                commands = {call.args[0]: call.args[1] for call in run.call_args_list}
                self.assertEqual(commands["mac"][-1], "tools/mac-build")
                if failure == "mac":
                    self.assertNotIn("lanes", commands)
                else:
                    tool = ("tools/check-fex-lanes", "--fex", str(paths[0].resolve()))
                    self.assertEqual(commands["lanes"], (
                        tool + ("--baseline", str(paths[1].resolve()), "--strict", "--min-passed", "231"),
                        tool + ("--mmx", "--strict", "--min-passed", "96"),
                        tool + ("--shifts", "--strict", "--min-passed", "20"),
                        tool + ("--avx", "--strict", "--min-passed", "361"),
                        tool + ("--legacy", "--strict", "--min-passed", "465"),
                        tool + ("--integer", "--strict", "--min-passed", "357"),
                        tool + ("--x87", "--strict", "--min-passed", "203"),
                        tool + ("--x87-f64", "--strict", "--min-passed", "131"),
                        tool + ("--bugs", "--strict", "--min-passed", "69"),
                        tool + ("--isa", "--strict", "--min-passed", "91"),
                        tool + ("--more", "--strict", "--min-passed", "12"),
                        tool + ("--flags", "--strict", "--min-passed", "2"),
                        tool + ("--widths", "--strict", "--min-passed", "14"),
                        tool + ("--root", "--strict", "--min-passed", "22"),
                        tool + ("--smoke", "--strict", "--min-passed", "18"),
                        tool + ("--smoke-bugs", "--strict", "--min-passed", "11"),
                        tool + ("--precision", "--strict", "--min-passed", "37"),
                        tool + ("--permutations", "--strict", "--min-passed", "14"),
                        tool + ("--gathers", "--strict", "--min-passed", "96"),
                        tool + ("--arithmetic", "--strict", "--min-passed", "15")))

    def test_thread_scaling_runs_last_after_success_and_propagates_failures(self):
        baseline = self.root / "serial build"
        for failure in ("mac", "tools", "thread-scaling", None):
            with self.subTest(failure=failure), mock.patch.object(
                    staged, "run_suite", side_effect=lambda name, *_: name != failure) as run:
                self.assertEqual(staged.verify(self.root, {}, thread_scaling=baseline), failure is None)
                commands = {call.args[0]: call.args[1] for call in run.call_args_list}
                self.assertEqual(commands["mac"][-1], "tools/mac-build")
                if failure in ("mac", "tools"):
                    self.assertNotIn("thread-scaling", commands)
                else:
                    self.assertEqual(run.call_args.args[0], "thread-scaling")
                    self.assertEqual(commands["thread-scaling"], ((
                        "tools/check-thread-scaling", "--require-parallel", "--samples", "21",
                        "--baseline", str(baseline.resolve())),))

    def test_wine_paths_require_successful_mac_build(self):
        paths = (self.root / "path cases.c", self.root / "environment cases.c")
        for failure in ("mac", "wine-paths", None):
            with self.subTest(failure=failure), mock.patch.object(
                    staged, "run_suite", side_effect=lambda name, *_: name != failure) as run:
                self.assertEqual(staged.verify(self.root, {}, wine_paths=paths), failure is None)
                commands = {call.args[0]: call.args[1] for call in run.call_args_list}
                self.assertEqual(commands["mac"][-1], "tools/mac-build")
                if failure == "mac":
                    self.assertNotIn("wine-paths", commands)
                else:
                    self.assertEqual(commands["wine-paths"],
                                     (("tools/check-wine-paths", *(str(p.resolve()) for p in paths)),))

    def test_dxil_probes_follow_lab_build_and_propagate_failures(self):
        for failure in ("lab", "dxil-grid", "dxil-quad", "dxil-scatter", "dxil-sums", "dxil-partition",
                        "dxil-tessellation", None):
            with self.subTest(failure=failure), mock.patch.object(
                    staged, "run_suite", side_effect=lambda name, *_: name != failure) as run:
                ok = staged.verify(self.root, {}, display=True, dxil_probes=True)
                self.assertEqual(ok, failure is None)
                commands = {call.args[0]: call.args[1] for call in run.call_args_list}
                for kind in ("grid", "quad", "scatter", "sums", "partition", "tessellation"):
                    suite = f"dxil-{kind}"
                    if failure == "lab":
                        self.assertNotIn(suite, commands)
                        continue
                    command = (f"tools/check-{suite}", "--black", "target/mac-lab/release/black")
                    if kind == "scatter":
                        command += ("--display", "tools/mac-lab")
                    self.assertEqual(commands[suite], (command,))

    def test_dxil_atomics_require_a_recent_validator_without_overriding_the_others(self):
        env = {"SPIRV_VAL": "ndk", "SPIRV_VAL_MAXIMAL": "modern"}
        with mock.patch.object(staged, "run_suite", side_effect=lambda name, *_: name != "dxil-atomic") as run:
            self.assertFalse(staged.verify(self.root, env, dxil_probes=True))
        validators = {c.args[0]: c.args[3]["SPIRV_VAL"] for c in run.call_args_list}
        self.assertEqual(validators.pop("dxil-atomic"), "modern")
        self.assertEqual(set(validators.values()), {"ndk"})

    def test_optional_dxil_suite_uses_private_inputs_and_propagates_failure(self):
        paths = tuple(self.root / name for name in ("src", "ref build", "diagnostics"))
        for passed in (False, True):
            with mock.patch.object(staged, "run_suite", side_effect=lambda name, *_: name != "dxil" or passed) as run:
                self.assertEqual(staged.verify(self.root, {}, compare_dxil=paths), passed)
                commands = {call.args[0]: call.args[1] for call in run.call_args_list}
                self.assertEqual(commands["dxil"], (("tools/compare-dxil", str(paths[0].resolve()),
                    str(paths[1].resolve()), "--captures", str(paths[2].resolve()), "--experimental"),))

    def test_display_suite_requires_success_and_checks_both_apis(self):
        for failure in ("lab", "pe", "mac", "display11", "display12", None):
            with self.subTest(failure=failure):
                calls = {}

                def run_suite(name, commands, root, env):
                    calls[name] = commands
                    return name != failure

                with mock.patch.object(staged, "run_suite", side_effect=run_suite):
                    self.assertEqual(staged.verify(self.root, {}, display=True), failure is None)
                for api in (11, 12):
                    if failure in ("lab", "pe", "mac"):
                        self.assertNotIn(f"display{api}", calls)
                    else:
                        self.assertEqual(calls[f"display{api}"], (f"tools/check-display{api} --no-build",))

    def test_display_does_not_wait_for_android_or_probe_execution(self):
        started = threading.Event()
        completed = set()
        def run_suite(name, commands, root, env):
            if name in ("android", "probes"):
                self.assertTrue(started.wait(4))
            if name.startswith("display"):
                self.assertTrue({"pe", "mac", "lab"}.issubset(completed))
                started.set()
            completed.add(name)
            return name != "android"

        with mock.patch.object(staged, "run_suite", side_effect=run_suite):
            self.assertFalse(staged.verify(self.root, {}, display=True))
        self.assertEqual(completed, set(staged.SUITES) | {"display11", "display12", "probes"})

    def test_rejected_capture_stops_before_cross_compilation(self):
        commands = (("tools/check-embedded-shaders", "--pair12", "a.pair"),)
        with mock.patch.object(staged, "replay_commands", return_value=commands), \
             mock.patch.object(staged, "run_suite", return_value=False) as run:
            self.assertFalse(staged.verify(self.root, {}, replay=True))
            run.assert_called_once_with("replay", commands, self.root, {})
        lines = ["PS rejected unsupported intrinsic\n", "pair 13 rejected: translation failed\n"]
        lines.extend(["PASS later\n"] * 64)
        self.assertIn("".join(lines[:2]), staged.failure_excerpt(lines))

    def test_replay_checks_content_and_keeps_each_path_as_one_argument(self):
        local = self.root / "private inputs"
        paths = []
        for folder, extension in (("shaders11", ".dxbc"), ("shader-pairs", ".pair")):
            data = extension.encode()
            path = local / folder / (hashlib.sha256(data).hexdigest() + extension)
            path.parent.mkdir(parents=True)
            path.write_bytes(data)
            paths.append(path)
        self.assertEqual(staged.replay_commands(local), (
            ("tools/check-embedded-shaders", "--shader11", str(paths[0])),
            ("tools/check-embedded-shaders", "--pair12", str(paths[1])),
        ))
        paths[0].write_bytes(b"changed")
        with self.assertRaisesRegex(ValueError, "hash mismatch"):
            staged.replay_commands(local)
        paths[0].unlink()
        paths[0].symlink_to(paths[1])
        with self.assertRaisesRegex(ValueError, "Unexpected"):
            staged.replay_commands(local)

    def test_explicit_replay_without_captures_does_not_publish(self):
        self.assertEqual(self.run_check(["--keep", "--replay"]), 1)
        self.assertIn("No private shader captures", self.output.getvalue())
        self.assertNotIn("verified_workspace=", self.output.getvalue())

    def test_default_still_cleans_up(self):
        with mock.patch.object(staged, "cache_dependencies") as cache:
            self.assertEqual(self.run_check([]), 0)
            cache.assert_not_called()
        self.assertFalse(list((self.root / ".local").iterdir()))
        self.assertNotIn("verified_workspace=", self.output.getvalue())

    def test_dependencies_only_published_after_success_and_stable_index(self):
        with mock.patch.object(staged, "cache_dependencies", return_value=None) as cache:
            self.assertEqual(self.run_check(["--cache-deps"], passed=False), 1)
            with self.assertRaisesRegex(SystemExit, "Index changed"):
                self.run_check(["--cache-deps"], end="changed")
            self.assertEqual(self.run_check(["--cache-deps"]), 0)
        self.assertEqual([call.kwargs for call in cache.call_args_list], [{}, {}, {}, {"publish": True}])

    def test_pe_reuse_still_executes_full_suite_with_new_translator(self):
        with mock.patch.object(staged, "run_suite", side_effect=lambda name, *_: name != "probes") as run:
            self.assertFalse(staged.verify(self.root, {}, reuse_pe=True))
        commands = {call.args[0]: call.args[1] for call in run.call_args_list}
        self.assertEqual(commands["pe"], ())
        self.assertEqual(commands["probes"], ("tools/mac-probes --reuse-pe", "tools/check-paths --reuse-mac"))
        self.assertEqual(commands["mac"], staged.SUITES["mac"])
        self.assertTrue(staged.SUITES["pe"])

    def test_pe_cache_publication_requires_success_and_stable_inputs(self):
        with (mock.patch.object(staged, "pe_key", side_effect=[b"a", b"a", b"a", b"b", b"a", b"a"]),
              mock.patch.object(staged, "cache_pe", return_value=False) as cache):
            self.assertEqual(self.run_check(["--cache-pe"], passed=False), 1)
            with self.assertRaisesRegex(SystemExit, "Index changed"):
                self.run_check(["--cache-pe"], end="changed")
            self.assertEqual(self.run_check(["--cache-pe"]), 0)
            self.assertEqual(self.run_check(["--cache-pe"]), 0)
        self.assertEqual([call.kwargs for call in cache.call_args_list], [{}, {}, {}, {}, {"publish": True}])

    def test_pe_inputs_cover_generators_build_script_and_toolchain(self):
        tools = self.root / "toolchain-x86_64" / "bin"
        tools.mkdir(parents=True)
        env = {"PATH": str(tools)}
        for name in ["python3"] + ["x86_64-w64-mingw32-" + n for n in ("gcc", "as", "ld", "dlltool", "windres")]:
            (tools / name).touch(mode=0o700)
        for name in ("probes/dxil/fixture", "tools/build-probe", "src/main.rs"):
            path = self.root / name
            path.parent.mkdir(parents=True)
            path.touch()
        key = staged.pe_inputs(self.root, env)
        (self.root / "src/main.rs").write_bytes(b"new translator")
        self.assertEqual(key, staged.pe_inputs(self.root, env))
        for name in ("probes/dxil/fixture", "tools/build-probe", "toolchain-x86_64/header.h"):
            (self.root / name).write_bytes(b"new")
            new = staged.pe_inputs(self.root, env)
            self.assertNotEqual(key, new)
            key = new
        with self.assertRaises(ValueError):
            staged.pe_inputs(self.root, dict(env, CPATH="elsewhere"))
        (self.root / "probes/vkguest.c").touch()
        env["BLACK_VULKAN_HEADERS"] = str(self.root / "headers")
        with self.assertRaisesRegex(ValueError, "missing Vulkan headers"):
            staged.pe_inputs(self.root, env)
        for name in ("vulkan/vulkan_core.h", "vk_video/codec.h"):
            header = self.root / "headers" / name
            header.parent.mkdir(parents=True)
            header.touch()
            before = staged.pe_inputs(self.root, env)
            header.write_bytes(b"updated")
            self.assertNotEqual(before, staged.pe_inputs(self.root, env))

    def test_pe_cache_is_verified_before_reuse(self):
        target = self.root / "target"
        target.mkdir()
        local = self.root / "private"
        local.mkdir()
        fresh = self.root / "fresh"
        fresh.mkdir()
        out = fresh / "target"
        out.mkdir()
        (out / "deps").mkdir()
        for name in ("good.exe", "second.exe", "other.dll"):
            (target / name).write_bytes(b"example")
        key = b"key"
        with contextlib.redirect_stdout(self.output):
            self.assertTrue(staged.cache_pe(self.root, local, key, publish=True))
            cache, = local.iterdir()
            self.assertFalse((cache / "other.dll").exists())
            self.assertTrue(staged.cache_pe(fresh, local, key))
            self.assertTrue((out / "deps").is_dir())
            for name in ("good.exe", "second.exe"):
                self.assertEqual((out / name).read_bytes(), b"example")
                self.assertFalse((out / name).samefile(cache / name))
                (out / name).unlink()
            bad = cache / "second.exe"
            bad.write_bytes(b"edited")
            self.assertFalse(staged.cache_pe(fresh, local, key))
            bad.unlink()
            self.assertFalse(staged.cache_pe(fresh, local, key))
            bad.symlink_to(target / "second.exe")
            self.assertFalse(staged.cache_pe(fresh, local, key))
            bad.unlink()
            os.link(target / "second.exe", bad)
            self.assertFalse(staged.cache_pe(fresh, local, key))
            self.assertFalse(list(out.glob("*.exe")))


class VerifiedDependencies(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.local = Path(temp.name).resolve()
        self.source = self.local / "source"
        self.fresh = self.local / "fresh"
        for path in (self.source, self.fresh):
            path.mkdir()
            (path / "Cargo.toml").write_text("package")
            (path / "Cargo.lock").write_text("".join(
                f'[[package]]\nname = "{name}"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n'
                for name in staged.DEPS))
        self.target = self.source / "target"
        for platform in ("mac", "lab/aarch64-linux-android"):
            for package in ("iced-x86", "lazy_static", "spin"):
                (self.target / platform / "release/.fingerprint" / (package + "-0123456789abcdef")).mkdir(parents=True)
        self.library = Path("mac/release/deps/libiced_x86-0123456789abcdef.rlib")
        for path in staged.dependency_files(self.target):
            (self.target / path).parent.mkdir(exist_ok=True)
            (self.target / path).write_bytes(b"payload")

    def fill(self):
        with contextlib.redirect_stdout(io.StringIO()):
            staged.cache_dependencies(self.source, self.local, publish=True)
        caches = list(self.local.glob("staged-deps-*"))
        if not caches and os.uname().sysname != "Darwin":
            self.skipTest("APFS clonefile required")
        self.assertEqual(len(caches), 1)
        return caches[0]

    def restore(self):
        with contextlib.redirect_stdout(io.StringIO()):
            staged.cache_dependencies(self.fresh, self.local)
        return self.fresh / "target"

    def test_clone_is_independent_and_only_includes_library_metadata_and_archives(self):
        for name in ("libblack.rlib", "probe.exe", "build-script-build", "libiced_x86.dll", "libproc.dylib"):
            (self.target / self.library.parent / name).touch()
        cache = self.fill()
        dst = self.restore()
        self.assertEqual({p.relative_to(dst) for p in dst.rglob("*") if p.is_file()},
                         set(staged.dependency_files(self.target)))
        self.assertFalse((cache / self.library).samefile(self.target / self.library))
        self.assertFalse((cache / self.library).samefile(dst / self.library))
        (dst / self.library).write_bytes(b"new")
        self.assertEqual((cache / self.library).read_bytes(), b"payload")

    def test_complete_decoder_chain_for_host_and_legion_cli(self):
        self.fill()
        dst = self.restore()
        for platform in ("mac", "lab/aarch64-linux-android"):
            for crate in ("spin", "lazy_static", "iced_x86"):
                archive = dst / platform / "release/deps" / f"lib{crate}-0123456789abcdef.rlib"
                self.assertEqual(archive.read_bytes(), b"payload")

    def test_hash_failure_keeps_bad_cache_until_verified_replacement(self):
        cache = self.fill()
        (cache / self.library).write_bytes(b"changed")
        with contextlib.redirect_stdout(io.StringIO()):
            stale = staged.cache_dependencies(self.fresh, self.local)
            self.assertFalse((self.fresh / "target").exists())
            self.assertEqual((cache / self.library).read_bytes(), b"changed")
            staged.cache_dependencies(self.source, self.local, publish=True, repair=stale)
        old, = self.local.glob(".stale-cargo-*")
        self.assertEqual((old / cache.name / self.library).read_bytes(), b"changed")
        self.assertEqual((self.restore() / self.library).read_bytes(), b"payload")

    def test_repair_does_not_replace_a_concurrent_publish(self):
        cache = self.fill()
        (cache / self.library).write_bytes(b"changed")
        with contextlib.redirect_stdout(io.StringIO()):
            stale = staged.cache_dependencies(self.fresh, self.local)
            cache.rename(self.local / "old")
            (self.target / self.library).write_bytes(b"rebuilt elsewhere")
            self.fill()
            (self.target / self.library).write_bytes(b"later")
            staged.cache_dependencies(self.source, self.local, publish=True, repair=stale)
        self.assertEqual((self.restore() / self.library).read_bytes(), b"rebuilt elsewhere")
        self.assertFalse(list(self.local.glob(".stale-cargo-*")))

    def test_cold_changed_inputs_and_unavailable_clone_fall_back_to_empty_target(self):
        self.assertFalse(self.restore().exists())
        cache = self.fill()
        for file in ("Cargo.toml", "Cargo.lock"):
            path = self.fresh / file
            old = path.read_bytes()
            path.write_bytes(b"changed")
            self.assertFalse(self.restore().exists())
            path.write_bytes(old)
        with mock.patch.object(staged.ctypes, "CDLL", side_effect=OSError):
            self.assertFalse(self.restore().exists())
        (cache / self.library).write_bytes(b"corrupt")
        self.assertFalse(self.restore().exists())
        self.assertEqual(sorted(p.name for p in self.fresh.iterdir()), ["Cargo.lock", "Cargo.toml"])

    def test_cache_rejects_executable_bits_and_links_even_with_matching_content(self):
        library = self.fill() / self.library
        library.chmod(0o700)
        self.assertFalse(self.restore().exists())
        library.unlink()
        library.hardlink_to(self.target / self.library)
        self.assertFalse(self.restore().exists())
        library.unlink()
        library.symlink_to(self.target / self.library)
        self.assertFalse(self.restore().exists())
        library.parent.rename(self.local / "discarded")
        library.parent.symlink_to(self.target / self.library.parent, target_is_directory=True)
        self.assertFalse(self.restore().exists())

    def test_registry_clones_only_packages_in_lock_and_excludes_local_artifacts(self):
        for name in ("black", "ring", "unknown", "spin"):
            path = self.target / "mac/release/build" / (name + "-0123456789abcdef")
            path.mkdir(parents=True)
            script = path / "build-script-build"
            script.write_bytes(name.encode())
            script.chmod(0o755)
        for name in ("black", "ring", "unknown", "spin"):
            (self.target / self.library.parent / f"lib{name}-0123456789abcdef.dylib").touch()
        files = set(staged.registry_files(self.target, {"spin", "lazy_static", "iced-x86"}))
        self.assertIn(self.library, files)
        self.assertEqual([p.name for p in files if p.suffix == ".dylib"], ["libspin-0123456789abcdef.dylib"])
        scripts = [p for p in files if p.name == "build-script-build"]
        self.assertEqual([p.parent.name for p in scripts], ["spin-0123456789abcdef"])
        with contextlib.redirect_stdout(io.StringIO()):
            staged.cache_dependencies(self.source, self.local, registry=True, publish=True)
            if not list(self.local.glob("staged-registry-*")) and os.uname().sysname != "Darwin":
                self.skipTest("APFS clonefile required")
            cache, = self.local.glob("staged-registry-*")
            staged.cache_dependencies(self.fresh, self.local, registry=True)
            dest = self.fresh / "target"
            self.assertEqual({p.relative_to(dest) for p in dest.rglob("*") if p.is_file()}, files)
            self.assertTrue(os.access(dest / scripts[0], os.X_OK))
            self.assertFalse((cache / scripts[0]).samefile(dest / scripts[0]))
            (cache / scripts[0]).chmod(0o644)
            dest.rename(self.fresh / "retained")
            staged.cache_dependencies(self.fresh, self.local, registry=True)
            self.assertFalse(dest.exists())
            (cache / scripts[0]).chmod(0o755)
            (cache / scripts[0]).write_bytes(b"changed")
            staged.cache_dependencies(self.fresh, self.local, registry=True)
            self.assertFalse(dest.exists())

    def test_registry_key_ignores_only_local_empty_dxil_switches(self):
        base = b'[features]\napk = []\nlab = ["dep:snow"]\n'
        empty = base + b'wave-dxil = []\ntyped-dxil = []\n'
        self.assertEqual(staged.dependency_manifest(empty), base)
        for change in (b'wave-dxil = ["dep:snow"]\n', b'other = []\n',
                       b'[package.metadata]\nwave-dxil = []\n'):
            self.assertEqual(staged.dependency_manifest(base + change), base + change)

    def test_registry_rejects_linked_output_and_local_path_package(self):
        fp = self.target / "mac/release/.fingerprint/spin-0123456789abcdef"
        (fp / "linked").symlink_to(self.target / self.library)
        with self.assertRaisesRegex(ValueError, "linked"):
            list(staged.registry_files(self.target, {"spin"}))
        (fp / "linked").unlink()
        with (self.source / "Cargo.lock").open("a") as f:
            f.write('[[package]]\nname = "private"\n')
        with mock.patch.object(staged, "clone_dependencies") as clone, contextlib.redirect_stdout(io.StringIO()):
            staged.cache_dependencies(self.source, self.local, registry=True, publish=True)
            clone.assert_not_called()

    def test_no_publication_for_a_local_dependency(self):
        path = self.source / "Cargo.lock"
        path.write_text(path.read_text().replace("registry+", "path+"))
        with mock.patch.object(staged, "clone_dependencies") as clone, contextlib.redirect_stdout(io.StringIO()):
            staged.cache_dependencies(self.source, self.local, publish=True)
            clone.assert_not_called()
