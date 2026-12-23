from importlib.machinery import SourceFileLoader
from importlib.util import module_from_spec, spec_from_loader
from pathlib import Path
import unittest

LOADER = SourceFileLoader("bench_calls", str(Path(__file__).resolve().parents[1] / "bench-calls"))
bench = module_from_spec(spec_from_loader(LOADER.name, LOADER))
LOADER.exec_module(bench)


class BenchCalls(unittest.TestCase):
    def test_reports_median_and_spread(self):
        self.assertEqual(bench.summary([{"a": 2.0}, {"a": 3.0}, {"a": 2.5}]), {"a": (2.5, 0.5)})

    def test_parses_rows_and_rejects_failed_calls_and_empty_output(self):
        row = "guest debug case locks 0000000000000014 000000000000000a 000000000000000"
        self.assertEqual(bench.parse(row + "0"), {"locks": 2.0})
        for output in (row + "1", "panic"):
            with self.assertRaises(ValueError):
                bench.parse(output)


if __name__ == "__main__":
    unittest.main()
