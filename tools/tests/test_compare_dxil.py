import contextlib
import hashlib
import io
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

TOOL = runpy.run_path(str(Path(__file__).resolve().parents[1] / "compare-dxil"))
VALIDATE = TOOL["validate_reference"]
COMPARE = TOOL["compare"]


class CompareDXIL(unittest.TestCase):
    def test_experimental_groups_only_reference_successes_and_detects_swaps(self):
        with tempfile.TemporaryDirectory() as tmp:
            files = []
            for data in (b"a", b"b", b"c", b"d", b"e"):
                path = Path(tmp) / (hashlib.sha256(data).hexdigest() + ".dxil")
                path.write_bytes(data)
                files.append(path)

            def log(accepted):
                lines = []
                for i, path in enumerate(files, 1):
                    lines.append(f"shader {i}")
                    if i not in accepted:
                        lines.append(f'shader {i} rejected: CS intrinsic "{path.name}"')
                lines.append(f"D3D12 shaders validated={len(accepted)}/5")
                return subprocess.CompletedProcess([], 1, "\n".join(lines) + "\n")

            patches = {"METADATA": lambda b: ("cs", 0), "validate_reference": lambda e, v, b: b != b"e"}
            for new in ({1, 2}, {2}):
                text = io.StringIO()
                with (mock.patch.dict(COMPARE.__globals__, patches),
                      mock.patch.object(subprocess, "run", side_effect=[log({1}), log(new)]) as run,
                      contextlib.redirect_stdout(text)):
                    if 1 in new:
                        COMPARE(files, "ref", "val", experimental=True)
                    else:
                        with self.assertRaisesRegex(SystemExit, "lost"):
                            COMPARE(files, "ref", "val", experimental=True)
                        self.assertIn(f"lost {files[0].name} CS intrinsic", text.getvalue())
                    self.assertIn(f"reference_valid_rejections={4 - len(new)} CS intrinsic", text.getvalue())
                    self.assertEqual(run.call_args.args[0][1], "--experimental12")

    def test_only_clean_rejection_counts_as_missing_support(self):
        for rc in (1, -9, 2, 4, 0):
            with self.subTest(rc=rc), mock.patch.object(subprocess, "run", return_value=mock.Mock(
                    returncode=rc, stdout=b"invalid")):
                with self.assertRaises(ValueError):
                    VALIDATE("ref", "val", b"shader")
        with mock.patch.object(subprocess, "run", return_value=mock.Mock(returncode=3)):
            self.assertFalse(VALIDATE("ref", "val", b"shader"))

    def test_invalid_spirv_stops_comparison(self):
        spirv = b"\x03\x02\x23\x07"
        with mock.patch.object(subprocess, "run", side_effect=[
            mock.Mock(returncode=0, stdout=spirv), subprocess.CalledProcessError(1, "validator")
        ]) as run:
            with self.assertRaises(subprocess.CalledProcessError):
                VALIDATE("ref", "val", b"shader")
            self.assertEqual(run.call_args.args[0], ["val", "--target-env", "vulkan1.3", "-"])
            self.assertTrue(run.call_args.kwargs["check"])

    def test_classification_tracks_identities_and_fails_if_data_changes(self):
        with tempfile.TemporaryDirectory() as tmp:
            files = []
            for data in (b"a", b"b", b"c", b"d"):
                path = Path(tmp) / (hashlib.sha256(data).hexdigest() + ".dxil")
                path.write_bytes(data)
                files.append(path)
            log = ("shader 1\nshader 2\nshader 3\n" +
                   f'shader 3 rejected: unsupported "{files[2].name}"\nshader 4\n' +
                   f'shader 4 rejected: unsupported "{files[3].name}"\nD3D12 shaders validated=2/4\n')
            text = io.StringIO()
            patches = {"METADATA": lambda b: ("cs", 0), "validate_reference": lambda e, v, b: b in (b"a", b"c")}
            with (mock.patch.dict(COMPARE.__globals__, patches),
                  mock.patch.object(subprocess, "run", return_value=mock.Mock(returncode=1, stdout=log)),
                  contextlib.redirect_stdout(text)):
                COMPARE(files, "ref", "val")
                self.assertIn("both=1 black_only=1 reference_only=1 neither=1", text.getvalue())
                files[0].write_bytes(b"other")
                with self.assertRaisesRegex(ValueError, "changed"):
                    COMPARE(files, "ref", "val")
