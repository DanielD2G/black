import importlib.util
import os
from pathlib import Path
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location("lab", Path(__file__).resolve().parents[1] / "lab.py")
lab = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lab)


class DisplayLaunch(unittest.TestCase):
    def test_foreground_requires_offer_and_explicit_request(self):
        for foreground, offer in (("0", "12" * 34), ("1", ""), ("1", "12" * 34)):
            with (self.subTest(foreground=foreground, offer=bool(offer)),
                  mock.patch.dict(os.environ, BLACK_TEST_FOREGROUND=foreground),
                  mock.patch.object(lab, "shell") as shell,
                  mock.patch.object(lab, "pair") as pair):
                lab.launch("test", lambda script: offer, "/tmp/black")
                if foreground == "1" and offer:
                    shell.assert_called_once_with("test", "am", "start", "-W", "-n",
                                                  "com.danielg.droiddeck.black/.BlackActivity")
                else:
                    shell.assert_not_called()
                self.assertEqual(pair.call_count, int(bool(offer)))
