import runpy
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

rates = runpy.run_path(str(Path(__file__).parents[1] / "check-vulkan-caps"))["display_rates"]


class VulkanCaps(unittest.TestCase):
    def test_rates(self):
        text = ('DisplayDeviceInfo{"Built-in": modeId 1, renderFrameRate 60.000004, '
                'supportedModes [{id=1, fps=165.0}, {id=2, fps=119.99999}, '
                '{id=3, fps=165.0}], colorMode 0, fps=1}')
        self.assertEqual(list(rates(text)), ["display Hz current=60.000 supported=120.000,165.000"])

    def test_absent_and_external(self):
        self.assertEqual(list(rates("override fps=120")), [])
        text = 'DisplayDeviceInfo{"HDMI": supportedModes [{id=1, refreshRate=59.94}]}'
        self.assertEqual(list(rates(text)), ["display Hz current=unknown supported=59.940"])
