import contextlib
import io
from pathlib import Path
import runpy
import unittest


class MallocOwners(unittest.TestCase):
    def test_resizes_belong_to_the_caller_on_both_hosts(self):
        report = runpy.run_path(str(Path(__file__).parents[1] / "malloc-owners"))["report"]
        for prefix in ("_", ""):
            names = {"a": prefix + "black_resize", "b": prefix + "bind_set12"}
            log = ["compat malloc_live native=1048576",
                   "compat malloc_stack native 524288 1 a b",
                   "compat malloc_stack native 524288 1 b"]
            with contextlib.redirect_stdout(io.StringIO()) as output:
                report(log, names.get, False)
            self.assertEqual(output.getvalue().splitlines()[1].split(),
                             ["1.00", "MiB", "2", "native", names["b"]])
