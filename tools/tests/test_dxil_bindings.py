import runpy
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

regression = runpy.run_path(str(Path(__file__).resolve().parents[1] / "check-dxil-bindings"))[
    "regression"
]


class BindingReports(unittest.TestCase):
    def setUp(self):
        self.accepted = {
            "links": [[0, 0, 4], [160, 0, 36]],
            "hypothetical_uav_dxgi": 28,
            "capabilities": ["Shader"],
            "group": [8, 8, 1],
            "words": [12, 11, 10],
        }
        self.rejected = {"rejected": "static binding"}
        self.old = dict(a=self.accepted, b=self.rejected)

    def test_same_total_can_hide_a_regression(self):
        rows = dict(a=self.rejected, b=self.accepted)
        self.assertEqual(list(regression(self.old, rows)), ["regressed a"])

    def test_missing_input_is_distinct_from_a_rejection(self):
        self.assertEqual(list(regression(self.old, {"a": self.accepted})), ["missing b"])

    def test_changed_contract(self):
        for key, value in (
            ("group", [8, 4, 2]),
            ("hypothetical_uav_dxgi", 41),
            ("links", [[0, 0, 8], [160, 0, 36]]),
            ("capabilities", ["Shader", "ImageQuery"]),
        ):
            with self.subTest(key=key):
                rows = dict(self.old, a={**self.accepted, key: value})
                self.assertEqual(list(regression(self.old, rows)), ["regressed a"])

    def test_improvement_and_size_change(self):
        rows = dict(a=dict(self.accepted, words=[12, 11, 9]), b=self.accepted, c=self.rejected)
        self.assertEqual(list(regression(self.old, rows)), [])

    def test_buffer_contract_includes_stride_and_counter(self):
        slots = [[163, "structured", 2], [171, "counter", 0]]
        report = dict(group=[64, 1, 1], capabilities=["Shader"], buffers=slots, words=[50])
        self.assertEqual(list(regression(dict(a=report), dict(a=dict(report, words=[48])))), [])
        for changed in (
            slots[:1],
            [[163, "structured", 4], slots[1]],
            [slots[0], [170, "counter", 0]],
        ):
            rows = dict(a=dict(report, buffers=changed))
            self.assertEqual(list(regression(dict(a=report), rows)), ["regressed a"])

    def test_rejected_shader_preserves_proven_view_contract(self):
        contract = {"images": [[3, "2D", "uint", 2, 0, [1]]]}
        report = dict(self.rejected, view_contract=contract)
        old = dict(a=report)
        self.assertEqual(list(regression(old, old)), [])
        changed = dict(self.rejected, view_contract={"images": [[3, "2D", "uint", 2, 0, [0]]]})
        for replacement in (self.rejected, changed):
            self.assertEqual(
                list(regression(old, dict(a=replacement))), ["changed view contract a"]
            )
