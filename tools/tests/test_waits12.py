from pathlib import Path
import subprocess
import unittest


class Waits(unittest.TestCase):
    def test_fence_and_next_submission(self):
        events = """0 gpu shown 0 0
100 w signal-on b 7
110 w signal a 7
130 x queue-wait c 10
140 x queue-for a 7
150 x wait-event a 7
160 x sleep ff 0
200 gpu signalled a 7
300 gpu mark 0 0
500 fence arrived 0 180
510 fence retire-all 0 0
550 x woke ff 0
600 w execute b 1
620 gpu list d 3
700 gpu listed d 0
730 gpu submit 0 0
900 gpu shown 0 0"""
        data = ''.join(f'compat tl12 frame=40 us={line}\n' for line in events.splitlines())
        tool = Path(__file__).resolve().parents[1] / 'waits12'
        result = subprocess.check_output([tool, '--detail'], input=data, text=True)
        self.assertIn('empty=0.220 producer=0.090 queue=0.020 list=0.080 submit=0.030', result)
        self.assertIn('x c waits a:7 from w b', result)
        self.assertIn('x ff a:7 from w b', result)
        self.assertIn('to-mark=0.150 device=0.200 wake=0.050', result)
        self.assertEqual(subprocess.check_output([tool], input=data + data, text=True).count('empty='), 1)
