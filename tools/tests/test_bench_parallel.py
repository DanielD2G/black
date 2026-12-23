from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
import unittest

LOADER = SourceFileLoader("bench_parallel", str(Path(__file__).resolve().parents[1] / "bench-parallel"))
bench = module_from_spec(spec_from_loader(LOADER.name, LOADER))
LOADER.exec_module(bench)


class BenchParallel(unittest.TestCase):
    def test_ratio_uses_medians_and_reports_spread(self):
        native = [{"a": (2.0, "h")}, {"a": (4.0, "h")}, {"a": (3.0, "h")}]
        black = [{"a": (6.0, "h")}, {"a": (9.0, "h")}, {"a": (6.0, "h")}]
        self.assertEqual(bench.compare(native, black), {"a": (2.0, 0.5)})

    def test_rejects_different_results_and_empty_output(self):
        with self.assertRaises(ValueError):
            bench.compare([{"a": (1.0, "h")}], [{"a": (1.0, "x")}])
        with self.assertRaises(ValueError):
            bench.parse("panic")

    def test_parses_rows(self):
        row = "guest debug case calls 0000000000000014 000000000000000a 00000000000000ff"
        self.assertEqual(bench.parse(row), {"calls": (2.0, "00000000000000ff")})


if __name__ == "__main__":
    unittest.main()
