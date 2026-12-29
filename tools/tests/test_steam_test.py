import contextlib
import importlib.machinery
import importlib.util
import io
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
loader = importlib.machinery.SourceFileLoader("steam_test", str(Path(__file__).resolve().parents[1] / "steam-test"))
steam = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(steam)


class Case(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.enterContext(mock.patch.dict(os.environ, {}, clear=True))
        self.enterContext(mock.patch.object(steam, "ROOT", self.root))


class TestCaptures(Case):
    def test_program_data_upload_selects_only_private_runtime_libraries(self):
        base = self.root / "Shared"
        folder = base / "Vendor Inc" / "1.2"
        folder.mkdir(parents=True)
        (folder / "Runtime.DLL").write_bytes(b"fixture")
        (folder / "preferences.json").write_bytes(b"excluded")
        self.assertEqual(list(steam.program_libraries(base)),
                         [("ProgramData/Vendor Inc/1.2/Runtime.DLL", b"fixture")])
        (folder / "redirect").symlink_to(self.root)
        with self.assertRaises(ValueError):
            list(steam.program_libraries(base))
        (folder / "redirect").unlink()
        (folder / "hardlink.dll").hardlink_to(folder / "Runtime.DLL")
        with self.assertRaises(ValueError):
            list(steam.program_libraries(base))

    def test_shader_capture_private_exact_and_repeatable(self):
        def container(size):
            return b"DXBC" + bytes(20) + size.to_bytes(4, "little") + bytes(size - 28)

        pair = container(10000) + container(14576)
        path = self.root / "rejected.pair"
        self.assertIsNone(steam.fetch_shaders(self.root))
        path.write_bytes(pair)
        saved = steam.fetch_shaders(self.root)
        self.assertEqual(saved, steam.fetch_shaders(self.root))
        self.assertEqual(saved.parent, Path(".local/shader-pairs"))
        self.assertEqual((self.root / saved).read_bytes(), pair)
        self.assertEqual((self.root / saved).stat().st_mode & 0o777, 0o600)
        for bad in (pair + b"junk", pair[:-1], bytes(64)):
            path.write_bytes(bad)
            with self.assertRaises(ValueError):
                steam.fetch_shaders(self.root)
        self.assertEqual(len(list((self.root / saved.parent).iterdir())), 1)

    def test_single_shader_capture_requires_exactly_one_private_container(self):
        blob = b"DXBC" + bytes(20) + (13000).to_bytes(4, "little") + bytes(12972)
        path = self.root / "rejected.dxbc"
        self.assertIsNone(steam.fetch_shaders(self.root, single=True))
        path.write_bytes(blob)
        saved = steam.fetch_shaders(self.root, single=True)
        self.assertEqual(saved.parent, Path(".local/shaders11"))
        self.assertEqual(saved.suffix, ".dxbc")
        self.assertEqual((self.root / saved).read_bytes(), blob)
        self.assertEqual((self.root / saved).stat().st_mode & 0o777, 0o600)
        self.assertIsNone(steam.fetch_shaders(self.root))
        for bad in (blob + blob, blob[:-1], bytes(13000)):
            path.write_bytes(bad)
            with self.assertRaises(ValueError):
                steam.fetch_shaders(self.root, single=True)

    def test_batch_capture_validates_all_containers_before_saving(self):
        def shader(size):
            return b"DXBC" + bytes(20) + size.to_bytes(4, "little") + bytes(size - 28)

        first, second = shader(13000), shader(515)
        path = self.root / "rejected.batch"
        self.assertEqual(steam.fetch_shader_batch(self.root), [])
        for data in (first + second[:-1], first + bytes(32), first + b"x", second * 17, shader(131073)):
            path.write_bytes(data)
            with self.assertRaises(ValueError):
                steam.fetch_shader_batch(self.root)
            self.assertFalse((self.root / ".local/shaders11").exists())
        path.write_bytes(first + second + first)
        saved = steam.fetch_shader_batch(self.root)
        self.assertEqual(len(saved), 2)
        for file, blob in zip(saved, [first, second]):
            self.assertEqual(file.parent, Path(".local/shaders11"))
            self.assertEqual(file.suffix, ".dxbc")
            self.assertEqual((self.root / file).read_bytes(), blob)
            self.assertEqual((self.root / file).stat().st_mode & 0o777, 0o600)

    @staticmethod
    def diagnostic_shader(stage, mask, pad=4):
        import struct

        code = struct.pack("<II4sIII", stage << 16 | 0x60, 7 + pad // 4, b"DXIL",
                           0x100, 16, 4 + pad) + b"BC\xc0\xde" + bytes(pad)
        return (b"DXBC" + bytes(16) + struct.pack("<7I", 1, 88 + len(code), 4, 48, 64, 72, 80)
                + struct.pack("<4sIQ4sI4sI4sI", b"SFI0", 8, mask, b"ISG1", 0, b"OSG1", 0,
                              b"DXIL", len(code)) + code)

    def test_diagnostics12_verified_snapshot_uses_its_private_repository(self):
        import hashlib

        shared = self.root / ".local"
        shared.mkdir(mode=0o700)
        snapshot = self.root / "target" / "verify-a5_b234z"
        snapshot.mkdir(mode=0o700, parents=True)
        local = snapshot / ".local"
        local.symlink_to(shared, target_is_directory=True)
        samples = [self.diagnostic_shader((0, 1, 5)[i % 3], i + 1, 6248 if i < 14 else 6280)
                   for i in range(15)]
        payload = b"".join(hashlib.sha256(blob).digest() + blob for blob in samples)
        self.assertEqual(len(payload), 95972)
        self.enterContext(mock.patch.object(steam, "ROOT", snapshot))
        self.enterContext(mock.patch.object(steam, "lab_file", return_value=(payload, "")))
        with self.assertRaisesRegex(steam.Diagnostic12Error, "untrusted-root"):
            steam.fetch_diagnostics12(self.root)
        (snapshot / ".verified-tree").write_text("a" * 40 + "\n")
        saved = steam.fetch_diagnostics12(self.root)
        self.assertEqual(len(saved), 15)
        for (_, _, path), blob in zip(saved, samples, strict=True):
            self.assertEqual((self.root / path).read_bytes(), blob)
            self.assertTrue((snapshot / path).samefile(self.root / path))
        shared.chmod(0o755)
        with self.assertRaisesRegex(steam.Diagnostic12Error, "untrusted-root"):
            steam.fetch_diagnostics12(self.root)
        shared.chmod(0o700)
        local.unlink()
        elsewhere = self.root / "elsewhere"
        elsewhere.mkdir(mode=0o700)
        local.symlink_to(elsewhere, target_is_directory=True)
        with self.assertRaisesRegex(steam.Diagnostic12Error, "untrusted-root"):
            steam.fetch_diagnostics12(self.root)
        self.assertFalse((elsewhere / "diagnostics12").exists())

    def test_diagnostics12_errors_distinguish_transfer_integrity_and_metadata_without_guest_text(self):
        import hashlib

        blob = self.diagnostic_shader(0, 1)
        valid = hashlib.sha256(blob).digest() + blob
        bad = self.diagnostic_shader(1, 0)
        for response, reason in [
            (RuntimeError("PRIVATE"), "read"), (ValueError("PRIVATE"), "read"),
            (None, "missing-batch"),
            ((valid + valid[:-1], ""), "size sample=2"),
            ((valid + bytes(32) + blob, ""), "digest sample=2"),
            ((valid + valid, ""), "duplicate sample=2"),
            ((hashlib.sha256(bad).digest() + bad, ""), "metadata sample=1"),
        ]:
            with mock.patch.object(steam, "lab_file", side_effect=[response]), contextlib.redirect_stderr(io.StringIO()) as err:
                steam.report_diagnostics12(self.root)
                self.assertEqual(err.getvalue(), f"DXIL diagnostics unavailable ({reason})\n")

    def test_diagnostics12_keep_bounded_distinct_compute_programs(self):
        import hashlib

        def sample(mask, n):
            blob = self.diagnostic_shader(5, mask, 4 * n)
            if not mask and n == 1:
                blob = blob.replace(b"SFI0", b"HASH")
            return hashlib.sha256(blob).digest() + blob

        for mask in (0, 0x06000000):
            payload = b"".join(sample(mask, i) for i in range(1, 5))
            with mock.patch.object(steam, "lab_file", return_value=(payload, "")):
                rows = steam.fetch_diagnostics12(self.root)
                self.assertEqual([(s, m) for s, m, _ in rows], [("cs", mask)] * 4)
                self.assertEqual(len({path for _, _, path in rows}), 4)
            for i in (1, 5):
                with mock.patch.object(steam, "lab_file", return_value=(payload + sample(mask, i), "")):
                    with self.assertRaisesRegex(steam.Diagnostic12Error, "duplicate sample=5"):
                        steam.fetch_diagnostics12(self.root)

    def test_diagnostics12_filter_rejects_other_masks_and_keeps_hard_bounds(self):
        import hashlib
        for value in ("", "x", "0x", "-1", "10000000000000000", "1;env", "0x5\n"):
            with mock.patch.dict(os.environ, BLACK_TEST_CS_MASK12=value), self.assertRaises(ValueError):
                steam.compute_mask12()
        with mock.patch.dict(os.environ, BLACK_TEST_CS_MASK12="0x4000"):
            mask = steam.compute_mask12()
        self.assertEqual(mask, 0x4000)

        def entry(i, stage=5, flags=mask):
            blob = self.diagnostic_shader(stage, flags, 4 * i)
            return hashlib.sha256(blob).digest() + blob

        valid = b"".join(entry(i) for i in range(1, 17))
        for payload in (valid + entry(17), entry(1) * 2, entry(1, 0), entry(1, 5, 0x6004000)):
            with mock.patch.object(steam, "lab_file", return_value=(payload, "")):
                with self.assertRaises(ValueError):
                    steam.fetch_diagnostics12(self.root, mask)
        with mock.patch.object(steam, "lab_file", return_value=(valid, "")):
            self.assertEqual(len(steam.fetch_diagnostics12(self.root, mask)), 16)
            with self.assertRaises(ValueError):
                steam.fetch_diagnostics12(self.root)

    def test_diagnostics12_verify_each_shader_before_saving_private_samples(self):
        import hashlib

        shader = self.diagnostic_shader
        def record(blob):
            return hashlib.sha256(blob).digest() + blob

        batch = self.root / "diagnostics12.batch"
        folder = self.root / ".local/diagnostics12"
        mask = 0x8000000000000040
        samples = [shader(5, mask, 13000), shader(1, mask), shader(0, 1), shader(0, 2),
                   shader(3, 0), shader(4, 0)]
        valid = b"".join(map(record, samples))
        self.assertEqual(steam.fetch_diagnostics12(self.root), [])
        batch.write_bytes(bytes(262145))
        with self.assertRaises(ValueError):
            steam.fetch_diagnostics12(self.root)
        batch.write_bytes(valid)
        saved = steam.fetch_diagnostics12(self.root)
        self.assertEqual(saved, steam.fetch_diagnostics12(self.root))
        self.assertEqual([(s, m) for s, m, _ in saved],
                         [("cs", mask), ("vs", mask), ("ps", 1), ("ps", 2), ("hs", 0), ("ds", 0)])
        self.assertEqual(folder.stat().st_mode & 0o777, 0o700)
        for (_, _, path), blob in zip(saved, samples, strict=True):
            self.assertEqual(path, Path(".local/diagnostics12") / (hashlib.sha256(blob).hexdigest() + ".dxil"))
            self.assertEqual((self.root / path).stat().st_mode & 0o777, 0o600)
            self.assertEqual((self.root / path).read_bytes(), blob)
        self.assertFalse((self.root / ".local/shader-pairs").exists())
        self.assertFalse((self.root / ".local/shaders11").exists())

        folder.rename(self.root / "valid")
        invalid = [valid[:-1], valid + b"x", valid[:-1] + b"!", valid + record(shader(0, 1, 8)),
                   record(shader(0, 0)), record(shader(2, mask)),
                   b"".join(record(shader(1, i + 1)) for i in range(17))]
        for offset in (0, 20, 24, 28, 32, 48, 52, 80, 84, 88, 92, 96, 100, 104, 108, 112):
            bad = bytearray(shader(0, 3))
            bad[offset] ^= 128
            invalid.append(valid + record(bad))
        for payload in invalid:
            with mock.patch.object(steam, "lab_file", return_value=(payload, "")):
                with self.assertRaises(ValueError):
                    steam.fetch_diagnostics12(self.root)
                self.assertFalse(folder.exists())
        with mock.patch.object(steam, "lab_file", return_value=(valid, "")):
            folder.symlink_to(self.root / "valid")
            with self.assertRaises(ValueError):
                steam.fetch_diagnostics12(self.root)
            folder.unlink()
            folder.mkdir(mode=0o700)
            folder.chmod(0o755)
            with self.assertRaises(ValueError):
                steam.fetch_diagnostics12(self.root)
            self.assertEqual(list(folder.iterdir()), [])


class TestRun(Case):
    """A run against a device and a Steamroid made of two functions and a folder."""

    ENDED = dict(ok=True, log="1.log", black="tree abc", patches=[], frame_ms=900, frames=400, seconds=10.0, fps=40.0,
                 exit=dict(code=143, requested=True))

    def setUp(self):
        super().setUp()
        self.answer = dict(self.ENDED)
        self.log = "elapsed_us=5\n"
        self.written = {}
        self.plays, self.pushed, self.removed, self.made = [], {}, [], []
        case = self

        class Lab:
            def __init__(self, serial, name):
                self.path = "/device/" + name

            def create(self, *folders):
                case.made.extend(folders)

            def push(self, source, name):
                source = Path(source)
                case.pushed[name] = (source.read_bytes() if source.is_file() else
                                     {p.relative_to(source).as_posix(): p.read_bytes() for p in source.rglob("*") if p.is_file()})

            def pull(self, name, target):
                Path(target).mkdir()
                for file, data in case.written.items():
                    (Path(target) / file).write_bytes(data)

            def remove(self):
                case.removed.append(self.path)

        def play(serial, *args):
            self.plays.append([str(arg) for arg in args])
            if args == ("--stop",):
                return 0, dict(ok=True)
            if isinstance(self.answer, BaseException):
                raise self.answer
            return 0, self.answer

        self.enterContext(mock.patch.multiple(steam.steamroid, Lab=Lab, play=play, game_log=lambda serial: self.log))
        self.enterContext(mock.patch.object(steam, "documented", return_value={
            "BLACK_GPU_OPS", "BLACK_PERF", "BLACK_TIER2", "BLACK_PERF_DIR", "BLACK_GAME_ROOT", "BLACK_DUMP11"}))
        self.out = self.enterContext(contextlib.redirect_stdout(io.StringIO()))
        self.err = self.enterContext(contextlib.redirect_stderr(io.StringIO()))

    def run_game(self, env=None, **options):
        self.plays.clear()
        return steam.run("test", "hades", 40, env=env or {}, **options)

    def sent(self):
        args = self.plays[0]
        return dict(args[i + 1].split("=", 1) for i, arg in enumerate(args) if arg == "--env")

    def test_launches_this_checkout_as_a_release_with_private_saves(self):
        self.assertEqual(self.run_game(), 0)
        self.assertEqual(self.plays[0][:6], ["hades", "--black", str(self.root), "--seconds", "40", "--release"])
        self.assertEqual(self.sent()["BLACK_SAVE_SHARED"], "0")
        self.assertTrue(self.sent()["BLACK_SAVE_DIR"].startswith("/device/run-"))
        self.assertEqual(len(self.plays), 1)
        self.assertEqual(len(self.removed), 1)
        self.assertTrue(self.out.getvalue().endswith("exit=0\n"))

    def test_shared_saves_only_when_asked(self):
        self.run_game({"BLACK_TEST_SAVES": "shared"})
        self.assertEqual(self.sent(), {"BLACK_STEAM_ACHIEVEMENTS": "0"})
        with self.assertRaisesRegex(ValueError, "BLACK_TEST_SAVES"):
            self.run_game({"BLACK_TEST_SAVES": "1"})
        self.assertFalse(self.plays)

    def test_documented_switches_travel_and_the_rest_are_named(self):
        self.run_game({"BLACK_GPU_OPS": "feb4,copies", "BLACK_TIER2": "0", "BLACK_GAME_ARGS": "/MSAA=false", "HOME": "x",
                       "BLACK_TYPO": "1", "BLACK_GAME_ROOT": "/x", "BLACK_PERF_DIR": "/Users/x", "BLACK_FAST": "1",
                       "BLACK_TEST_SECONDS": "2"})
        self.assertEqual({k: v for k, v in self.sent().items() if not k.startswith(("BLACK_SAVE", "BLACK_STEAM"))},
                         {"BLACK_GPU_OPS": "feb4,copies", "BLACK_TIER2": "0"})
        self.assertEqual(self.plays[0][-2:], ["--args", "/MSAA=false"])
        warned = [line.split()[1] for line in self.err.getvalue().splitlines()]
        self.assertEqual(warned, ["BLACK_GAME_ROOT", "BLACK_PERF_DIR", "BLACK_TYPO"])

    def test_never_changes_the_achievements_of_the_player(self):
        steam.documented.return_value.add("BLACK_STEAM_ACHIEVEMENTS")
        for env in ({}, {"BLACK_STEAM_ACHIEVEMENTS": "1"}):
            self.run_game(env)
            self.assertEqual([arg for arg in self.plays[0] if "ACHIEVEMENTS" in arg], ["BLACK_STEAM_ACHIEVEMENTS=0"])

    def test_exit_codes_tell_a_stop_from_a_failure(self):
        for change, code in ((dict(exit=dict(code=0, requested=False)), 0), (dict(exit=dict(code=1, requested=False)), 1),
                             (dict(exit=dict(code=139, requested=False), frame_ms=None, ok=False), 1),
                             (dict(exit=None, frame_ms=None, ok=False, error="no picture"), 2)):
            with self.subTest(change=change):
                self.answer = {**self.ENDED, **change}
                self.assertEqual(self.run_game(), code)
                self.assertTrue(self.out.getvalue().endswith(f"exit={code}\n"))
        self.assertEqual(self.plays[-1], ["--stop"])

    def test_the_game_is_closed_and_the_folder_removed_after_an_interruption(self):
        for failure in (KeyboardInterrupt(), RuntimeError("play.sh ended with 3 and no answer")):
            self.removed.clear()
            self.answer = failure
            with self.subTest(failure=failure), self.assertRaises(type(failure)):
                self.run_game()
            self.assertEqual(self.plays[-1], ["--stop"])
            self.assertEqual(len(self.removed), 1)

    def test_a_refused_launch_is_a_failed_test(self):
        self.answer = dict(ok=False, error="Black did not build or load")
        with self.assertRaisesRegex(RuntimeError, "did not build"):
            self.run_game()

    def test_patches_invalidate_a_measurement(self):
        self.answer["patches"] = ["render-75"]
        with self.assertRaisesRegex(RuntimeError, "render-75"):
            self.run_game()

    def test_flight_trace_and_cpu_profile_share_the_private_output(self):
        self.written["black.perf"] = b"black-perf 1\nsamples"
        self.written["black.trace"] = b"BLKTRC2\0" + bytes(56)
        self.assertEqual(self.run_game({"BLACK_PROFILER": "flight"}), 0)
        self.assertEqual(self.sent()["BLACK_PERF_DIR"], self.removed[0] + "/out")
        for kind in ("perf", "trace"):
            path = next(line.split()[-1] for line in self.out.getvalue().splitlines()
                        if line.startswith(kind + " saved "))
            self.assertEqual((self.root / path).read_bytes(), self.written["black." + kind])

    def test_perf_comes_back_from_the_folder_of_the_run(self):
        self.written["black.perf"] = b"black-perf 1\nsamples"
        self.assertEqual(self.run_game({"BLACK_PERF": "1"}), 0)
        self.assertEqual(self.sent()["BLACK_PERF_DIR"], self.removed[0] + "/out")
        path = next(line for line in self.out.getvalue().splitlines() if line.startswith("perf saved ")).split()[-1]
        self.assertEqual((self.root / path).read_bytes(), self.written["black.perf"])
        self.written.clear()
        self.run_game({"BLACK_PERF": "1"})
        self.assertIn("perf unavailable (no black.perf)", self.out.getvalue())

    def test_dumps_are_kept_and_other_runs_leave_nothing(self):
        self.written["frame.bin"] = b"frame"
        self.run_game()
        self.assertEqual(list((self.root / ".local").iterdir()), [])
        self.run_game({"BLACK_DUMP11": "1"})
        path = next(line for line in self.out.getvalue().splitlines() if line.startswith("dumps saved ")).split()[-1]
        self.assertEqual((self.root / path / "frame.bin").read_bytes(), b"frame")
        self.assertEqual(self.sent()["BLACK_DUMP11"], self.sent()["BLACK_SAVE_DIR"].replace("/saves", "/out"))
        self.assertNotIn("warning", self.err.getvalue())

    def test_bench_plays_on_an_empty_profile_and_needs_its_end(self):
        events = steam.bench.read()
        self.answer["exit"] = dict(code=0, requested=False)
        with mock.patch.object(steam.bench, "summary", return_value="bench startup_ms=1") as summary:
            self.assertEqual(self.run_game(recording=events), 0)
        summary.assert_called_once_with(self.log, events)
        sent = self.sent()
        self.assertEqual(self.pushed["in/input.pad"], steam.bench.encode(events))
        self.assertTrue(sent["BLACK_USER_FILES"].endswith("/in/user"))
        self.assertEqual(sent["BLACK_SAVE_SHARED"], "0")
        self.assertEqual(sent["BLACK_LOAD_STATS"], "1")
        self.assertIn("in/user", self.made)
        self.answer = dict(self.ENDED)
        with self.assertRaisesRegex(RuntimeError, "did not finish"):
            self.run_game(recording=events)

    def test_program_data_and_frame_recorder_reach_the_device(self):
        shared = self.root / "Shared"
        shared.mkdir()
        (shared / "Runtime.dll").write_bytes(b"library")
        recorder = self.root / "target/frame12/frame12.dll"
        recorder.parent.mkdir(parents=True)
        recorder.write_bytes(b"recorder")
        self.run_game({"BLACK_TEST_PROGRAM_DATA": str(shared), "BLACK_TEST_FRAME12": "world"})
        self.assertEqual(self.pushed["in/"], {"Runtime.dll": b"library"})
        self.assertEqual(self.pushed["frame12.dll"], b"recorder")
        self.assertEqual(self.sent()["BLACK_FRAME12"], "/device/frame12/world")
        # The recording stays for tools/frame12 pull, only an older one is deleted.
        self.assertEqual([path for path in self.removed if "frame12" in path], ["/device/frame12/world"])


if __name__ == "__main__":
    unittest.main()
