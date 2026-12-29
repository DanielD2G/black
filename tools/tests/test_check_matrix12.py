"""The matrix: its cells, what the level obliges for them, the programs, the values, the reader of the journal and the runner."""
from collections import Counter
import io
import json
import math
import os
from pathlib import Path
import re
import signal
import struct
import subprocess
import sys
import tempfile
import time
import unittest

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / folder) for folder in ("tools/matrix12", "tools/tests", "probes/dxil")]
import cells
import drive
from fake_matrix12 import Fake
import judge
import matrix

CELLS = {cell[0]: cell for cell in cells.cells}


def pick(*keys):
    return [CELLS[key] for key in keys]


def log(*lines):
    """What Black prints when the probe says these lines. Black says the ones with one of these words itself."""
    return "".join(f"{line}\n" if line.startswith(("compat ", "returned ", "stopped: ")) else f'guest debug "{line}"\n'
                   for line in lines)


class TestCells(unittest.TestCase):
    def test_the_mac_list_names_only_finished_checks(self):
        path = ROOT / "tools/matrix12/mac.txt"
        self.assertTrue(path.is_file())
        names = set()
        for line in path.read_text().splitlines():
            if line.startswith("#"):
                continue
            name, verdict, *_ = line.split("\t")
            self.assertIn(name.split(":")[0], CELLS)
            self.assertIn(verdict, judge.VERDICTS)
            self.assertNotIn(verdict, ("open", "mute", "time"))
            self.assertNotIn(name, names)
            names.add(name)

    def test_draws_with_offsets_and_instance_rates(self):
        draws = [fields for key, _, fields in cells.cells if key.startswith("buffer/vertex/")]
        self.assertEqual({f["step"] for f in draws if f.get("startinstance")}, {1, 2})
        self.assertEqual({f["base"] for f in draws if f.get("startindex")}, {3, -3})
        self.assertTrue(any(f.get("startvertex") for f in draws))

    def test_sampler_axes_filters_and_comparisons_are_independent(self):
        samplers = [f for key, _, f in cells.cells if key.startswith("sampler/") and f]
        self.assertLessEqual({4, 16}, {int(f["filter"], 0) for f in samplers})
        self.assertEqual({f["compare"] for f in samplers if int(f["filter"], 0) == 0x94}, {2, 7})
        self.assertTrue(any(f.get("dim") == "3D" and len({f["address"], f["addressv"], f["addressw"]}) == 3 for f in samplers))
        self.assertEqual({f["aniso"] for f in samplers if f.get("ratio") == 8}, {2, 16})

    def test_a_key_names_one_cell_and_a_check_stands_once_in_it(self):
        self.assertEqual(len(CELLS), len(cells.cells))
        for key, steps, fields in cells.cells:
            self.assertRegex(key, r"^[a-z0-9]+(/[A-Za-z0-9_.>+-]+)+$")
            self.assertEqual(len(set(steps)), len(steps), key)
            self.assertLessEqual(len(steps), 8, key)
            self.assertFalse([value for value in fields.values() if " " in str(value) or value == ""], key)

    def test_the_groups_have_the_cells_and_checks_of_the_plan(self):
        """A cell that somebody drops by accident is a question that nobody asks any more."""
        whole, quick = Counter(), Counter()
        for key, steps, _ in cells.cells:
            for count in [whole] + [quick] * cells.quick(key):
                count.update({key.split("/")[0]: 1 + 1j * len(steps)})
        plan = dict(caps=(167, 167, 167, 167), make=(135, 241, 135, 241), copy=(382, 992, 167, 443), read=(642, 1728, 302, 875),
                    store=(358, 760, 149, 318), draw=(237, 378, 117, 206), depth=(72, 72, 72, 72), state=(217, 290, 217, 290),
                    clear=(350, 600, 150, 299), mips=(35, 35, 35, 35), alias=(43, 76, 43, 76), buffer=(172, 347, 85, 175),
                    msaa=(150, 254, 88, 164), sampler=(49, 49, 49, 49), behave=(36, 36, 36, 36))
        self.assertEqual({name: (whole[name].real, whole[name].imag, quick[name].real, quick[name].imag) for name in whole}, plan)
        self.assertEqual(list(whole), cells.GROUPS)  # The cells come group by group.
        self.assertEqual((sum(whole.values()), sum(quick.values())), (3045 + 6025j, 1812 + 3446j))

    def test_the_formats_name_their_family_and_only_known_letters(self):
        self.assertEqual(len(cells.formats), 110)
        for form in cells.formats.values():
            self.assertIn(form.parent, cells.formats)
            self.assertLessEqual(set(form.need + form.may), {*judge.BITS, "4", "8"}, form.name)
            self.assertFalse(set(form.need) & set(form.may), form.name)
            self.assertLessEqual(set(form.image), set("SLCBIADy-"), form.name)
        # Typeless formats stand for their members, and have no use of their own.
        self.assertFalse([f.name for f in cells.formats.values() if not f.typed and set(f.need) - set("123CM")])

    def test_the_list_numbers_the_suspects_first_and_gives_each_a_batch(self):
        suspects, rest = pick("make/28", "make/40"), pick("caps/28", "state/depth/LESS-write")
        text = cells.text(rest, alone=suspects, seconds=7, spoil=3).splitlines()
        self.assertEqual(text[:2], ["seconds 7", "spoil 3"])
        self.assertIn("format 29 R8G8B8A8_UNORM_SRGB 27", text)
        self.assertEqual(text[-6:], ["batch 1", "make/28 sizes,footprints res=28", "make/40 sizes,footprints res=40", "batch 32",
                                     "caps/28 raw res=28", "state/depth/LESS-write color,depth ds=40 depth=1 zwrite=1 zfunc=2"])


class TestLevel(unittest.TestCase):
    def test_every_check_has_a_rule(self):
        rules = Counter(judge.rule(key, step, fields) for key, steps, fields in cells.cells for step in steps)
        self.assertEqual(rules, dict(obliged=5526, optional=476, refused=23))
        for name, rule in {"read/R32_FLOAT/2D:compare": "obliged", "read/R16G16B16A16_FLOAT/2D:linear": "obliged",
                           "store/R16_UNORM/2D:load": "optional", "store/R16_UNORM/2D:store": "obliged",
                           "draw/B4G4R4A4_UNORM/2D:write": "optional", "msaa/R32G32B32A32_FLOAT/4x:resolve": "obliged",
                           "msaa/R32G32B32A32_FLOAT/2x:resolve": "optional", "msaa/D16_UNORM/4x:load": "obliged",
                           "msaa/D16_UNORM/4x:min": "optional", "alias/heap-0:value": "optional",
                           "alias/heap-44:value": "obliged", "behave/existing-heap:value": "refused",
                           "make/66:refused": "refused", "make/113:refused": "optional",
                           "make/28:footprints": "obliged", "make/100:footprints": "optional",
                           "caps/create-12_0:raw": "obliged", "caps/create-12_2:raw": "refused"}.items():
            key, step = name.split(":")
            self.assertEqual(judge.rule(key, step, CELLS[key][2]), rule, name)

    def test_what_a_texture_may_be(self):
        def rule(form, shape, flags):
            return judge.made(form, judge.SHAPES[[a + b for a, b in judge.SHAPES].index(shape)], flags)

        for (form, shape, flags), want in {
                (28, "2D", "-"): "obliged", (28, "CUBEA.mips", "RU"): "obliged", (28, "2D", "D"): "refused",
                (27, "2D", "RUS"): "obliged", (29, "2D", "U"): "refused",  # sRGB only takes stores through its family.
                (28, "2D.4x", "-"): "refused", (28, "2D.4x", "R"): "obliged", (28, "2D.4x", "RU"): "refused",
                (28, "2D.4x", "RS"): "refused", (28, "2D.2x", "R"): "optional", (28, "2D.8x", "R"): "obliged",
                (2, "2D.8x", "R"): "optional", (40, "2D.4x", "D"): "obliged", (40, "3D", "D"): "refused",
                (39, "2DA.mips", "DN"): "obliged", (40, "2D", "-"): "optional", (44, "2D.mips", "D"): "obliged",
                (71, "2D.mips", "-"): "obliged", (71, "1D", "-"): "refused", (71, "2D", "R"): "refused",
                (103, "2D", "-"): "obliged", (103, "2D.mips", "-"): "refused", (6, "2D", "R"): "optional",
                (100, "2D", "-"): "optional", (191, "2D", "-"): "refused"}.items():
            self.assertEqual(rule(form, shape, flags), want, (form, shape, flags))
        asked = Counter(judge.made(form.id, shape, flags) for form in cells.formats.values() if form not in cells.planes
                        for shape in judge.SHAPES for flags in judge.SETS)
        self.assertEqual(asked, dict(refused=8572, obliged=5250, optional=594))

    def test_who_is_in_the_way(self):
        for name, who in {"read/R8G8_B8G8_UNORM/2D:load": "driver", "read/R8G8B8A8_UNORM/2D:load": "black",
                          "read/19.R32_FLOAT_X8X24_TYPELESS/2D:linear": "driver",
                          "read/19.R32_FLOAT_X8X24_TYPELESS/2D:point": "black", "store/B5G6R5_UNORM/2D:store": "driver",
                          "buffer/R32_UINT/atomic:add": "black", "buffer/B5G6R5_UNORM/vertex:fetch": "driver",
                          "msaa/R8G8B8A8_UNORM/8x:resolve": "driver"}.items():
            key, step = name.split(":")
            self.assertEqual(judge.who(key, step, CELLS[key][2]), who, name)


class TestJournal(unittest.TestCase):
    ASKED = pick("make/28", "copy/R8_UNORM/2D", "read/R8_UNORM/2D")

    def read(self, *lines, asked=ASKED):
        return judge.journal(log(*lines), asked)

    def test_a_line_that_cannot_be_read_is_never_lost(self):
        begin, end = ["+ 2 read/R8_UNORM/2D", "> 2 2"], "~ 2 2 make=1"
        text = log(*begin) + 'guest debug "- 2 load bad=9/9 at=0,0,0,0,0 got=1 want=2"compat of another thread\n' + log(end)
        out = judge.journal(text, self.ASKED)
        self.assertEqual((len(out.odd), out.found), (1, {"read/R8_UNORM/2D": {}}))
        out = judge.journal(log(*begin) + 'compat half a line guest debug ". 2 load"\n' + log(end), self.ASKED)
        self.assertEqual(len(out.odd), 1)
        out = judge.journal(log(*begin) + 'guest debug ". 2 lo', self.ASKED)  # Killed there
        self.assertEqual((out.odd, out.working), ([], ["read/R8_UNORM/2D"]))
        out = self.read(*begin, "? 2 load compared 255 values and not 256", ". 2 point", end)
        self.assertEqual((out.odd, out.refused, out.found["read/R8_UNORM/2D"]["load"][0][0]), ([], None, "?"))
        self.assertEqual(len(self.read(*begin, "? 1 load compared 255 values and not 256", end).odd), 1)

    def test_only_a_batch_that_ends_counts(self):
        done = ["# level=0xc000 cells=3 spoil=0 alive=1 adapter=Some GPU 3", "+ 0 make/28", "* 0", "> 0 0",
                f"= 0 sizes {'0' * 136}", "- 0 footprints bad=1/9 at=0,0,0,1,0 got=1 want=2",
                "~ 0 0 make=5 record=0 gpu=1 pipelines=2 pipeline_us=30"]
        out = self.read(*done, "+ 1 copy/R8_UNORM/2D", "+ 2 read/R8_UNORM/2D", "* 1", "* 2", "> 1 2", ". 1 buffer")
        self.assertEqual(out.head["adapter"], "Some GPU 3")
        self.assertEqual(out.found, {"make/28": {"sizes": [("=", "0" * 136)],
                                                 "footprints": [("-", "bad=1/9 at=0,0,0,1,0 got=1 want=2")]}})
        self.assertEqual((out.working, out.odd, out.last), (["copy/R8_UNORM/2D", "read/R8_UNORM/2D"], [], "make/28"))
        self.assertEqual(out.times["pipeline_us"], 30)

    def test_the_cell_at_work_has_a_name_until_the_lists_run(self):
        begin = ["+ 1 copy/R8_UNORM/2D", "+ 2 read/R8_UNORM/2D"]
        for more, working in ([], ["read/R8_UNORM/2D"]), (["* 1"], ["copy/R8_UNORM/2D"]), (["* 1", "* 2", "> 1 2"], 2):
            out = self.read(*begin, *more)
            self.assertEqual(len(out.working) if working == 2 else out.working, working)
            self.assertEqual(out.batch, ["copy/R8_UNORM/2D", "read/R8_UNORM/2D"])

    def test_the_repetition_keeps_both_answers_and_its_own_messages(self):
        def answers(got):
            return [f"- 1 {step} bad=1/256 at=1,2,0,0,0 got={got} want=0" for step in ("buffer", "whole", "region")]

        out = self.read("+ 1 copy/R8_UNORM/2D", "compat survey skipped D3D12 copy: of a neighbor",
                        "+ 2 read/R8_UNORM/2D", "> 1 2",
                        *answers(1), *(f". 2 {step}" for step in ("load", "point", "linear", "gather")), "~ 1 2 make=1",
                        "+ 1 copy/R8_UNORM/2D", "* 1", "compat D3D12 thing rejected: a reason", "> 1 1", *answers(2), "~ 1 1 make=1")
        self.assertEqual([text[text.index("got="):] for _, text in out.found["copy/R8_UNORM/2D"]["whole"]],
                         ["got=1 want=0", "got=2 want=0"])
        self.assertEqual(out.said, {"copy/R8_UNORM/2D": ["compat D3D12 thing rejected: a reason"]})
        self.assertEqual((out.working, out.odd), ([], []))

    def test_what_does_not_fit_the_list_is_put_aside(self):
        begin, end = ["+ 1 copy/R8_UNORM/2D", "> 1 1"], "~ 1 1 make=1"
        for line in ("+ 1 copy/R8_UNORM/2D", "+ 7 make/28", "+ 0 make/29", "+ x make/28", "+", "* 2", "> 1 2", "~ 0 1", ". 2 load",
                     ". 1 load", ". 1", ". 1 buffer extra", "- 1 buffer", "- 1 buffer bad=0/0", "= 1 buffer 0x0", "% 1", "", "< 9",
                     "- 1 buffer bad=1/256 at=1"):
            out = self.read(*begin, line, *(f". 1 {step}" for step in ("buffer", "whole", "region")), end)
            self.assertEqual(len(out.odd), 1, line)
            self.assertEqual(set(out.found), {"copy/R8_UNORM/2D"}, line)
        out = self.read(*begin, ". 1 buffer", ". 1 buffer", end)
        self.assertEqual(len(out.odd), 1)
        for key, step, text in (("make/28", "sizes", "0" * 135), ("make/28", "sizes", "5" * 136), ("caps/28", "raw", "0x1 0x2"),
                                ("caps/OPTIONS", "raw", "0x1"), ("caps/create-12_0", "raw", "yes")):
            out = self.read(f"+ 0 {key}", "> 0 0", f"= 0 {step} {text}", "~ 0 0", asked=pick(key))
            self.assertEqual((len(out.odd), out.found), (1, {key: {}}), text)

    def test_how_a_process_ended(self):
        for lines, code, want in ((["returned 0x0"], 0, "returned"), (["returned 0x0"], -11, "crash"), ([], -11, "crash"),
                                  (["returned 0x2"], 0, "stop"), (["stopped: no handler"], 1, "stop"), ([], 124, "time"),
                                  (["stopped: Vulkan submit returned -4"], 1, "lost"), (["stopped: wait returned 2"], 1, "time"),
                                  (["! 0 31", "returned 0x0"], 0, "time"), (["+ 0 returned 0x0"], -9, "crash")):
            self.assertEqual(judge.ending(log(*lines), code)[0], want, (lines, code))
        self.assertIn("exit code -11", judge.ending("", -11)[1])


class TestVerdicts(unittest.TestCase):
    def verdicts(self, results, said=(), ends=(), extra=()):
        chosen = pick(*{**dict.fromkeys(results), **dict.fromkeys(extra)})
        results = {key: {step: [answer] if isinstance(answer, tuple) else answer for step, answer in checks.items()}
                   for key, checks in results.items()}
        return {name: verdict for name, verdict, _, _ in judge.verdicts(chosen, results, dict(said), dict(ends))}

    def test_one_of_each(self):
        right, wrong, no = (".", ""), ("-", "bad=1/9 at=0,0,0,0,0 got=1 want=2"), ("-", "hr=0x80070057 CreateCommittedResource")
        bits, bias = sum(bit for bit in judge.BITS.values() if bit > 0), "state/bias/D16_UNORM-constant"
        for name, want, args in (
                ("draw/R8_UNORM/2D:write", None, dict(results={"draw/R8_UNORM/2D": dict(write=right, blend=right)})),
                ("draw/R8_UNORM/2D:write", "wrong", dict(results={"draw/R8_UNORM/2D": dict(write=wrong)})),
                ("draw/R8_UNORM/2D:write", "mixed", dict(results={"draw/R8_UNORM/2D": dict(write=[wrong, right])})),
                ("draw/R8_UNORM/2D:write", "gap", dict(results={"draw/R8_UNORM/2D": dict(write=no)})),
                ("draw/R8_UNORM/2D:write", "wrong", dict(results={"draw/R8_UNORM/2D": dict(write=wrong)},
                                                           said={"draw/R8_UNORM/2D": ["survey skipped D3D12 draw"]})),
                ("store/R16_UNORM/2D:load", "wrong", dict(results={"store/R16_UNORM/2D": dict(store=right, load=wrong)},
                                                            said={"store/R16_UNORM/2D": ["survey skipped D3D12 draw"]})),
                ("store/R16_UNORM/2D:load", "wrong", dict(results={"store/R16_UNORM/2D": dict(store=right, load=wrong),
                                                                    "caps/56": dict(raw=("=", "0x0 0x0 1,1,1 1"))},
                                                           said={"store/R16_UNORM/2D": ["survey skipped D3D12 draw"]})),
                ("store/R16_UNORM/2D:load", "wrong", dict(results={"store/R16_UNORM/2D": dict(store=right, load=wrong),
                                                                   "caps/56": dict(raw=("=", "0x0 0x0 1,1,1 1"))})),
                ("draw/R8_UNORM/2D:write", "lie", dict(results={"draw/R8_UNORM/2D": dict(write=no),
                                                                "caps/61": dict(raw=("=", f"{bits:#x} 0x0 1,1,1 1"))})),
                ("draw/B4G4R4A4_UNORM/2D:write", "absent", dict(results={"draw/B4G4R4A4_UNORM/2D": dict(write=no)})),
                ("make/66:refused", None, dict(results={"make/66": dict(refused=no)})),
                ("make/66:refused", "loose", dict(results={"make/66": dict(refused=right)})),
                ("make/66:refused", "wrong", dict(results={"make/66": dict(refused=("-", "hr=0x0 CreateCommittedResource"))})),
                ("make/66:refused", "wrong", dict(results={"make/66": dict(refused=("-", "hr=0x887a0005 CreateCommittedResource"))})),
                ("alias/small-heap:value", None, dict(results={"alias/small-heap": dict(value=("-", "hr=0x80070057 CreatePlacedResource"))})),
                ("alias/small-heap:value", "wrong", dict(results={"alias/small-heap": dict(value=("-", "hr=0x80070057 CreateHeap"))})),
                ("behave/existing-heap:value", "wrong",
                 dict(results={"behave/existing-heap": dict(value=("-", "hr=0x80004002 OpenExistingHeapFromAddress"))})),
                ("state/raster/conservative:color", "wrong",
                 dict(results={"state/raster/conservative": dict(color=("-", "hr=0x8007000e CreateGraphicsPipelineState"))})),
                ("draw/B4G4R4A4_UNORM/2D:write", "gap",  # Allowed to be refused, but not like this.
                 dict(results={"draw/B4G4R4A4_UNORM/2D": dict(write=("-", "hr=0x887a0005 CreateCommittedResource"))})),
                ("state/create/cached-blob:color", "wrong", dict(results={"state/create/cached-blob": dict(color=("-", "hr=0x0 GetCachedBlob"))})),
                ("draw/mrt/other-format:write", "lived", dict(results={"draw/mrt/other-format": dict(write=right)})),
                ("make/113:refused", "absent", dict(results={"make/113": dict(refused=no)})),
                ("make/113:refused", None, dict(results={"make/113": dict(refused=right)})),
                ("draw/R8_UNORM/2D", "crash", dict(results={}, extra=["draw/R8_UNORM/2D"],
                                                   ends={"draw/R8_UNORM/2D": ("crash", "")})),
                ("draw/R8_UNORM/2D+31", "stop", dict(results={}, ends={"draw/R8_UNORM/2D+31": ("stop", "")})),
                ("draw/R8_UNORM/2D:blend", "mute", dict(results={"draw/R8_UNORM/2D": dict(write=right)})),
                ("draw/R8_UNORM/2D:blend", "mute", dict(results={"draw/R8_UNORM/2D": dict(write=right, blend=("?", "compared 1"))})),
                ("draw/R8_UNORM/2D:blend", "open", dict(results={}, extra=["draw/R8_UNORM/2D"])),
                (f"{bias}:depth", "wrong", dict(results={bias: dict(depth=("=", "40000000"))})),
                (f"{bias}:depth", None, dict(results={bias: dict(depth=("=", "3f800000"))})),
                ("caps/61:T", "silent", dict(results={"draw/R8_UNORM/2D": dict(write=right, blend=right),
                                                      "caps/61": dict(raw=("=", "0x0 0x0 1,1,1 1"))})),
                ("caps/61:T", "gap", dict(results={"caps/61": dict(raw=("=", "0x0 0x0 1,1,1 1"))})),
                ("caps/61:T", "gap", dict(results={"draw/R8_UNORM/2D": dict(write=wrong, blend=right),
                                                   "caps/61": dict(raw=("=", "0x0 0x0 1,1,1 1"))})),
                ("caps/61:M", "gap", dict(results={"caps/61": dict(raw=("=", f"{bits - judge.BITS['M']:#x} 0xffff 1,1,1 1"))})),
                ("caps/61:T", None, dict(results={"caps/61": dict(raw=("=", f"{bits:#x} 0xffff 1,1,1 1"))})),
                ("caps/VA:raw.0", "gap", dict(results={"caps/VA": dict(raw=("=", "0x0 0x28"))})),
                ("caps/VA:raw.0", None, dict(results={"caps/VA": dict(raw=("=", "0x28 0x28"))})),
                ("caps/ROOTS:raw.0", "gap", dict(results={"caps/ROOTS": dict(raw=("=", "0x0"))})),
                ("caps/28:raw", "gap", dict(results={"caps/28": dict(raw=("=", "hr=0x80004005"))})),
                ("caps/66:raw", None, dict(results={"caps/66": dict(raw=("=", "hr=0x80004005"))})),
                ("caps/OPTIONS9:raw", "absent", dict(results={"caps/OPTIONS9": dict(raw=("=", "hr=0x80070057"))})),
                ("caps/OPTIONS:raw", "gap", dict(results={"caps/OPTIONS": dict(raw=("=", "hr=0x80070057"))})),
                ("caps/OPTIONS:raw.4", "gap", dict(results={"caps/OPTIONS": dict(raw=("=", " ".join(["0x1"] * 15)))})),
                ("caps/create-11_1:raw", "gap", dict(results={"caps/create-11_1": dict(raw=("=", "0x887a0004"))})),
                ("caps/create-12_1:raw", "absent", dict(results={"caps/create-12_1": dict(raw=("=", "0x887a0004"))})),
                ("caps/create-12_2:raw", "loose", dict(results={"caps/create-12_2": dict(raw=("=", "0x1"))})),
                ("caps/create-12_2:raw", None, dict(results={"caps/create-12_2": dict(raw=("=", "0x887a0004"))})),
                ("caps/create-12_2:raw", "wrong", dict(results={"caps/create-12_2": dict(raw=("=", "0x887a0005"))}))):
            self.assertEqual(self.verdicts(**args).get(name), want, (name, args))

    def test_a_texture_has_one_line_for_each_answer_that_is_not_right(self):
        def digits(form):
            return "".join("2" if judge.made(form, shape, flags) == "refused" else "0"
                           for shape in judge.SHAPES for flags in judge.SETS)

        right = dict(footprints=(".", ""))
        self.assertEqual(self.verdicts({"make/28": dict(sizes=("=", digits(28)), **right)}), {})
        self.assertEqual(self.verdicts({"make/28": dict(sizes=("=", "1" + digits(28)[1:]), **right)}), {"make/28:1D.-": "gap"})
        for error in "34":  # No memory, or a failure other than a refusal. Even when depth is forbidden.
            answers = digits(28)[:2] + error + digits(28)[3:]
            self.assertEqual(self.verdicts({"make/28": dict(sizes=("=", answers), **right)}), {"make/28:1D.D": "wrong"})
        everything = Counter(self.verdicts({"make/40": dict(sizes=("=", "0" * 136), **right)}).values())
        self.assertEqual(everything, {"loose": digits(40).count("2")})

    def test_the_tables_count_by_group_and_family(self):
        chosen = pick("draw/R8_UNORM/2D", "draw/A8_UNORM/2D", "behave/empty-draw")
        lines = [("draw/R8_UNORM/2D:write", "gap", "", ""), ("draw/A8_UNORM/2D:write", "gap", "", ""),
                 ("behave/empty-draw", "stop", "", "")]
        groups, families = judge.tables(chosen, lines)
        self.assertEqual(groups, {("draw", "gap"): 2, ("behave", "stop"): 1})
        self.assertEqual(families, {("R8_TYPELESS", "gap"): 1, ("A8_UNORM", "gap"): 1, ("-", "stop"): 1})


class TestPrograms(unittest.TestCase):
    def test_the_header_has_every_program_as_the_runtime_wants_it(self):
        text = (ROOT / "probes/dxil/matrix.h").read_text()
        self.assertTrue(text.startswith(matrix.title), "run probes/dxil/matrix.py again")
        blobs = {name: bytes(map(int, body.replace("\n", "").rstrip(",").split(",")))
                 for name, body in re.findall(r"static const unsigned char (\w+)\[\] = \{\n(.*?)\};", text, re.S)}
        self.assertEqual(list(blobs), [name for name, *_ in matrix.programs])
        self.assertEqual(len(blobs), 73)
        roots = set()
        for name, blob in blobs.items():
            self.assertEqual((blob[:4], struct.unpack_from("<I", blob, 24)), (b"DXBC", (len(blob),)), name)
            self.assertEqual(blob[4:20], matrix.digest(blob[20:]), name)
            count, = struct.unpack_from("<I", blob, 28)
            parts = {blob[at:at + 4]: blob[at + 8:at + 8 + struct.unpack_from("<I", blob, at + 4)[0]]
                     for at in struct.unpack_from(f"<{count}I", blob, 32)}
            self.assertIn(b"DXIL", parts, name)
            roots.add(parts[b"RTS0"])
        self.assertEqual(len(roots), 1)  # The probe takes the root signature of any of them.
        self.assertEqual(struct.unpack_from("<I", *roots), (1,))  # D3D_ROOT_SIGNATURE_VERSION_1_0


class TestProbe(unittest.TestCase):
    def test_the_factors_leave_distinct_colors(self):
        text = (ROOT / "probes/matrix12/state.h").read_text()

        def values(name):
            return [float(x.strip().rstrip("f")) for x in re.search(name + r".*?\{([.0-9f, ]+)\}", text)[1].split(",")]

        s, d, constant = map(values, ("source", "ground_color", "blend_constant"))
        self.assertLess(1 - d[3], s[3])
        self.assertLess(s[3], 1 - float(CELLS["state/blend/src-SRC_ALPHA_SAT-low"][2]["dest"]) / 16)
        second = s[1:] + s[:1]
        factors = {1: [0]*4, 2: [1]*4, 11: [min(s[3], 1 - d[3])]*3 + [1]}
        for i, color in ((3, s), (5, [s[3]]*4), (7, [d[3]]*4), (9, d), (14, constant), (16, second), (18, [second[3]]*4)):
            factors[i], factors[i+1] = color, [1 - x for x in color]
        pictures = {}
        for key, _, fields in cells.cells:
            if re.fullmatch(r"state/blend/(src|dst)-[A-Z0-9_]+", key):
                color = tuple(a * factors[fields["src0"]][n] + b * factors[fields["dst0"]][n] for n, (a, b) in enumerate(zip(s, d)))
                if color in pictures:
                    self.assertEqual({key, pictures[color]}, {"state/blend/src-ONE", "state/blend/dst-ONE"})
                pictures[color] = key
        self.assertEqual(len(pictures), 33)

    def test_each_face_draws_and_rejects(self):
        fields = CELLS["state/stencil/two-sided-func"][2]
        text = (ROOT / "probes/matrix12/state.h").read_text()
        board = [int(x, 0) for x in re.search(r"stencils\[9\] = \{(.*?)\}", text)[1].split(", ")]
        for func, row in (("sfunc", board[:3] + board[6:]), ("bfunc", board[3:6])):
            self.assertEqual({bool(fields[func] - 1 & (1 if 90 < x else 2 if 90 == x else 4)) for x in row}, {True, False})

    def test_the_probe_knows_every_word_of_the_list(self):
        text = (ROOT / "probes/matrix12.c").read_text()
        one, many = ({name: int(count or 0) for name, count in re.findall(rf"\b{kind}\((\w+), (\d*)", text)} for kind in ("ONE", "MANY"))
        words = {word.replace("_", "-") for word in re.findall(r"\bWORD\((\w+)\)", text)}
        for key, steps, fields in cells.cells:
            self.assertLessEqual(set(steps), words, key)
            for name, value in fields.items():
                if name not in one:
                    self.assertLess(int(name[-1]), many[name[:-1]], (key, name))
                # What begins with a digit or a sign is a number, but for the names of shapes.
                if not re.fullmatch(r"-?\d+|0x[0-9a-f]+", str(value)):
                    self.assertIn(value, words, (key, name))
        self.assertFalse(words & {str(value) for value in range(4096)})

    def test_the_probe_asks_for_textures_in_the_order_of_the_judge(self):
        text = (ROOT / "probes/matrix12/make.h").read_text()
        self.assertIn(f"sets[SETS] = {{{', '.join(map(str, judge.SETS.values()))}}}", text)
        self.assertIn(f"dims[] = {{{', '.join('W_' + dim for dim in dict.fromkeys(dim for dim, _ in judge.SHAPES))}}}", text)
        singles = sum(not more.endswith("x") for _, more in judge.SHAPES)
        self.assertIn(f"SHAPES = {len(judge.SHAPES)}, SINGLES = {singles}, SETS = {len(judge.SETS)}", text)


class Bits:
    """Another way to read a texel or a block than the one of values.h, written from the specification."""

    def __init__(self, words):
        self.all, self.at = sum(word << 32 * i for i, word in enumerate(words)), 0

    def take(self, count):
        self.at += count
        return self.all >> self.at - count & (1 << count) - 1


def small_float(bits, mantissa):
    exponent, rest = bits >> mantissa & 31, bits & (1 << mantissa) - 1
    value = math.ldexp(rest, -14 - mantissa) if not exponent else math.ldexp((1 << mantissa) + rest, exponent - 15 - mantissa)
    return -value if bits >> mantissa + 5 & 1 else value


def one_component(kind, bits, value):
    signed = value - (value >> bits - 1 << bits)
    if kind in ("UINT", "SINT"):
        return value if kind == "UINT" else signed & 0xffffffff
    if kind == "FLOAT":
        return struct.unpack("<f", struct.pack("<I", value))[0] if bits == 32 else small_float(value, {16: 10, 11: 6, 10: 5}[bits])
    return value / ((1 << bits) - 1) if kind == "UNORM" else max(-1, signed / ((1 << bits - 1) - 1))


def linear(x):
    return x / 12.92 if x <= .04045 else ((x + .055) / 1.055) ** 2.4


def block_texel(name, words, i):
    """The texel i of 16, with every index that the block may have."""
    bits = Bits(words)

    def color(alpha):
        ends = [(b / 31, g / 63, r / 31) for _ in range(2) for b, g, r in [(bits.take(5), bits.take(6), bits.take(5))]]
        four = alpha or ends_raw(bits.all >> bits.at - 32)
        index = bits.all >> bits.at + 2 * i & 3
        near, far = ends
        mix = {0: near, 1: far, 2: [(2 * a + b) / 3 if four else (a + b) / 2 for a, b in zip(*ends)],
               3: [(a + 2 * b) / 3 if four else 0 for a, b in zip(*ends)]}[index]
        return [mix[2], mix[1], mix[0]]

    def ends_raw(value):
        return (value & 0xffff) > (value >> 16 & 0xffff)

    def single(signed):
        ends = [bits.take(8), bits.take(8)]
        if signed:
            ends = [max(-127, end - 256 * (end > 127)) for end in ends]
        index = bits.all >> bits.at + 3 * i & 7
        bits.take(48)
        a, b = ends
        steps = 7 if a > b else 5
        value = ends[index] if index < 2 else ((steps + 1 - index) * a + (index - 1) * b) / steps
        if a <= b and index > 5:
            value = (-127 if signed else 0, 127 if signed else 255)[index - 6]
        return value / (127 if signed else 255)

    if name.startswith("BC1"):
        return color(False) + [1]
    if name.startswith("BC2"):
        alpha = bits.all >> 4 * i & 15
        bits.take(64)
        return color(True) + [alpha / 15]
    if name.startswith("BC3"):
        alpha = single(False)
        return color(True) + [alpha]
    if name.startswith(("BC4", "BC5")):
        signed = name.endswith("SNORM")
        return [single(signed), single(signed) if name[2] == "5" else 0, 0, 1]
    weights = 0, 4, 9, 13, 17, 21, 26, 30, 34, 38, 43, 47, 51, 55, 60, 64
    if name.startswith("BC7"):
        while not bits.take(1):
            pass
        assert bits.at == 7, "mode 6"
        ends = [[bits.take(7) for _ in range(2)] for _ in range(4)]
        last = [bits.take(1) for _ in range(2)]
        ends = [[end << 1 | low for end, low in zip(pair, last)] for pair in ends]
    else:
        assert bits.take(5) == 3, "mode 11"
        ends = list(zip(*[[bits.take(10) for _ in range(3)] for _ in range(2)]))
    index = bits.take(3) if not i else (bits.take(3), bits.take(4 * (i - 1)), bits.take(4))[2]
    weight = weights[index]
    if name.startswith("BC7"):
        return [((64 - weight) * a + weight * b + 32 >> 6) / 255 for a, b in ends]
    result = []
    for pair in ends:
        whole = []
        for end in pair:
            if name.endswith("UF16"):
                whole.append(0 if not end else 0xffff if end == 1023 else (end << 16) + 0x8000 >> 10)
            else:
                size = 1024 - end if end > 511 else end
                size = 0 if not size else 0x7fff if size >= 511 else (size << 15) + 0x4000 >> 9
                whole.append(-size if end > 511 else size)
        value = (64 - weight) * whole[0] + weight * whole[1] + 32 >> 6
        if name.endswith("UF16"):
            result.append(small_float(value * 31 >> 6, 10))
        else:
            result.append(math.copysign(small_float(abs(value) * 31 >> 5, 10), value))
    return result + [1]


def decoded(form, words, x, y):
    """The four numbers of a texel, whole ones as their bits. None when nothing has a meaning."""
    name = form.name
    if name.startswith("BC"):
        value = None if name.endswith("TYPELESS") else block_texel(name, words, x % 4 + 4 * (y % 4))
    elif name.startswith(("R8G8_B8G8", "G8R8_G8B8")):
        bytes_ = [words[0] >> 8 * i & 255 for i in range(4)]
        red, green, blue = (0, (1, 3), 2) if name[0] == "R" else (1, (0, 2), 3)
        value = [bytes_[red] / 255, bytes_[green[x % 2]] / 255, bytes_[blue] / 255, 1]
    elif name.startswith("R9G9B9E5"):
        value = [math.ldexp(words[0] >> 9 * i & 511, (words[0] >> 27) - 24) for i in range(3)] + [1]
    elif re.match(r"[A-Z]\d+[A-Z]?\d*", name) and form.id not in range(100, 115) and form.id not in (89, 130):
        value, bits, found = [0, 0, 0, None], Bits(words), {}
        for part, kind in re.findall(r"((?:[A-Z]\d+)+)_(UNORM|SNORM|FLOAT|UINT|SINT|TYPELESS)", name):
            for letter, count in re.findall(r"([A-Z])(\d+)", part):
                raw = bits.take(int(count))
                if letter != "X" and kind != "TYPELESS":
                    value[{"D": 0, "R": 0, "S": 1, "G": 1, "B": 2, "A": 3}[letter]] = one_component(kind, int(count), raw)
                    found[kind] = 1
        if not found:
            return None
        if value[3] is None:
            value[3] = 1
    else:
        return None
    return value if value is None or not name.endswith("SRGB") else [linear(v) for v in value[:3]] + value[3:]


def step(form, c, value):
    """The most that an answer may be away from a number: one step of its component, or what 19.5.2 lets a block be."""
    if form.name.startswith(("BC1", "BC2", "BC3")):
        return (2.3 if form.name.endswith("SRGB") else 1) * (1 / 255 + .03)
    if form.id == 67:
        return .25  # The step beside 100: all components share an exponent.
    if form.name.startswith("BC") or form.id in (68, 69):
        return 1 / 255 * max(1, abs(value))
    bits = dict(re.findall(r"([A-Z])(\d+)", form.name)).get("RGBA"[c], dict(re.findall(r"([A-Z])(\d+)", form.name)).get("DGBA"[c]))
    if not bits:
        return 0
    if "FLOAT" in form.name:
        return max(2 ** -14, abs(value)) * 2 ** -{"32": 23, "16": 10, "11": 6, "10": 5}[bits]
    return (2.3 if form.name.endswith("SRGB") else 1) / (2 ** (int(bits) - ("SNORM" in form.name)) - 1)


class TestValues(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        with tempfile.TemporaryDirectory() as out:
            program = Path(out) / "matrix12"
            source = ROOT / "tools/tests/matrix12.c"
            subprocess.run(["cc", "-std=c11", "-O2", "-Wall", "-Wextra", "-Werror", source, "-o", program], check=True)
            names = "".join(f"{form.id} {form.name} {form.parent}\n" for form in cells.formats.values())
            cls.lines = subprocess.run([program], input=names, text=True, capture_output=True, check=True).stdout.splitlines()

    def test_the_pattern_means_what_the_specification_says(self):
        form, seen = None, Counter()
        for line in self.lines:
            kind, *words = line.split()
            if kind == "format":
                form = cells.formats[int(words[0])]
                mask = [int(word, 16) for word in line.split("mask=")[1].split(":")]
                continue
            if kind != "texel":
                break
            fields = {name: [int(word, 16) for word in value.split(":")] for name, value in (word.split("=") for word in words[2:])}
            x, y = (int(word[2:]) for word in words[:2])
            want = decoded(form, fields["raw"], x, y)
            if want is None:
                continue
            seen[form.id] += 1
            got, slack = (struct.unpack("<4f", struct.pack("<4I", *fields[name])) for name in ("value", "slack"))
            for c in range(4):
                where = form.name, line, want
                if form.integer and (form.name[0] != "D" or c == 1):  # The stencil is whole beside a depth.
                    self.assertEqual(fields["value"][c], want[c], where)
                else:
                    self.assertAlmostEqual(got[c], want[c], delta=1e-6 * max(1, abs(want[c])), msg=where)
                    self.assertLessEqual(slack[c], 1.01 * step(form, c, want[c]), where)
            if form.id not in cells.PLANES and not form.name.startswith("BC") and form.id not in (67, 68, 69):
                again, raw = ([word & m for word, m in zip(fields[name], mask)] for name in ("again", "raw"))
                self.assertEqual(again, raw, where)
        typed = [form.id for form in cells.known if form.typed]
        self.assertEqual(seen, dict.fromkeys(typed + [191], 80))

    def test_small_floats_round_to_the_nearest_and_to_the_even_one(self):
        seen = 0
        for line in self.lines:
            if line.startswith("half "):
                bits, half, eleven, ten = line.split()[1:]
                value, = struct.unpack("<f", bytes.fromhex(bits)[::-1] if len(bits) == 8 else bytes(4))
                self.assertEqual(half, f"{struct.unpack('<H', self.half(value))[0]:x}", value)
                for text, mantissa in (eleven, 6), (ten, 5):
                    small = max(0, value)
                    near = min(range((31 << mantissa) + 1), key=lambda n: (abs(small_float(n, mantissa) - small) if n < 31 << mantissa
                                                                           else abs(65536 - small) if small < 65536 else 0, n & 1))
                    self.assertEqual(int(text, 16), near, (value, mantissa))
                seen += 1
        self.assertEqual(seen, 18)

    @staticmethod
    def half(value):
        try:
            return struct.pack("<e", value)
        except OverflowError:
            return struct.pack("<H", 0x7c00)

    def test_a_converted_number_may_be_one_step_away(self):
        good = {"R8_UNORM 33 34", "R8_SNORM 80 81", "R8_SNORM ff 0", "R16_FLOAT 3bff 3c00", "R16_FLOAT 8000 0", "R16_FLOAT bc01 bc00",
                "R11G11B10_FLOAT 3bf 3c0", "R10G10B10A2_UNORM 100400 0", "B8G8R8X8_UNORM ff000000 0", "D24_UNORM_S8_UINT 5a000001 5a000000"}
        same = {"R8_SNORM 80 81", "R16_FLOAT 8000 0", "B8G8R8X8_UNORM ff000000 0"}
        lines = [line.split(" ", 1)[1].rsplit(" ", 1) for line in self.lines if line.startswith("near ")]
        self.assertEqual(len(lines), 18)
        for pair, bad in lines:
            self.assertEqual(bad, f"{int(pair not in good)}{int(pair not in same)}1", pair)

    def test_a_target_may_take_either_step_beside_a_number(self):
        """The first digits: wrong when the bits have to be exact, with .6 of a step and with 1.5. The last: spoiled."""
        want = {"R8_UNORM 80 0.5": 1001, "R8_UNORM 7f 0.5": 1001, "R8_UNORM 7e 0.5": 1101, "R8_UNORM 81 0.5": 1101,  # 127.5
                "R8_UNORM ff 7": 1, "R8_UNORM 40 0.25": 1001, "R8_UNORM 3f 0.25": 1101, "R8_SNORM c0 -0.5": 1001,
                "R8_SNORM 81 -7": 1, "R8_SNORM 40 -0.5": 1111, "R8G8B8A8_UNORM_SRGB bc 0.5": 1001,
                "R8G8B8A8_UNORM_SRGB 80 0.5": 1111, "R16_FLOAT 3800 0.5": 1, "R16_FLOAT 3801 0.5": 1001, "R16_FLOAT 3802 0.5": 1111,
                "R16_FLOAT 7e00 0.5": 1111, "R32_FLOAT 3f000001 0.5": 1111, "R32_FLOAT 3f000000 0.5": 1,
                "R8_UINT 0 0.5": 1, "R8_UINT 1 0.5": 1111}
        lines = [line.split(" ", 1)[1].rsplit(" ", 1) for line in self.lines if line.startswith("lands ")]
        self.assertEqual({pair: int(bad) for pair, bad in lines}, want)

    def test_a_wrong_value_and_a_spoiled_one_are_seen(self):
        lines = [line for line in self.lines if line[:1] in "-.?"]
        line, got = "- 9 {} bad=1/3 at=1,2,3,4,5 got={} want={}".format, "3f000000:40000000"
        wrong = [line("bits", "7:1ff", "7:ff"), line("numbers", got, "3f000000:4000a3d7")]
        spoiled = [line("bits", "7:ff", "6:ff"), line("numbers", got, "3fe00000:4000a3d7")]
        self.assertEqual(lines, wrong + 4 * spoiled + ["? 9 short compared 1 values and not 2"])


class TestDrive(unittest.TestCase):
    """The whole list against a probe that lies."""
    ONE, TWO, FAR = "read/R8_UNORM/2D", "read/R8_UINT/2D", "behave/empty-draw"

    def drive(self, seconds=600, stops=40, spoil=0, only=None, alone=False, **lies):
        fake = Fake(**lies)
        chosen = [cell for cell in cells.cells if not only or cell[0].startswith(only)]
        run = drive.drive(list(chosen), fake, time.monotonic() + seconds, stops, spoil=spoil, alone=alone)
        lines = {name: (verdict, text) for name, verdict, _, text in judge.verdicts(chosen, run.results, run.said, run.ends)}
        return fake, run, lines

    def found(self, lines, *names):
        """The verdicts of these cells, and that all other cells are as with a good device."""
        self.assertFalse({name: line for name, line in lines.items() if line[0] not in judge.HARMLESS
                          and name.split(":")[0] not in names})
        return {name: verdict for name, (verdict, _) in lines.items() if name.split(":")[0] in names}

    def test_a_good_device_has_nothing_but_what_it_does_not_announce(self):
        fake, run, lines = self.drive()
        self.assertEqual((fake.processes, run.why, run.odd), (1, None, []))
        self.assertEqual({name: verdict for name, (verdict, _) in lines.items()},
                         {"caps/16:3": "silent", "draw/mrt/other-format:write": "lived", "behave/release-after-execute:value": "lived"})
        self.assertEqual(run.head["adapter"], "A fake one")
        self.assertEqual(run.times["gpu"], sum(-(-len(cells.cells[i:i + 32]) // 32) for i in range(0, len(cells.cells), 32)))

    def test_a_crash_costs_only_its_cell(self):
        for lie, verdict in dict(crash="crash", silent="time", crash_list="crash", hang="time", lost="lost", cut="crash").items():
            with self.subTest(lie):
                fake, run, lines = self.drive(**{lie: [self.ONE]})
                self.assertEqual(self.found(lines, self.ONE), {self.ONE: verdict})
                self.assertIsNone(run.why)
                # The first process, the one with a batch for each suspect, the rest, and a question to the GPU for some.
                # A cell that ran out of time has a second try.
                self.assertLessEqual(fake.processes, 7 if verdict == "time" else 5)

    def test_several_crashes_in_one_batch_are_told_apart(self):
        names = [cell[0] for cell in cells.cells][::7][60:70]
        fake, run, lines = self.drive(crash_list=names)
        self.assertEqual(self.found(lines, *names), dict.fromkeys(names, "crash"))
        self.assertIsNone(run.why)

    def test_a_crash_of_the_repetition_does_not_hide_the_other_wrong_ones(self):
        both = self.ONE, self.TWO, "read/R8_SNORM/2D"
        _, run, lines = self.drive(wrong=[self.ONE], crash_again=[self.ONE], mixed=both)
        found = self.found(lines, *both)
        self.assertEqual(found.pop(self.ONE), "crash")
        self.assertEqual((set(found.values()), {name.split(":")[0] for name in found}), ({"mixed"}, set(both[1:])))
        self.assertIsNone(run.why)

    def test_a_batch_that_only_stops_together(self):
        _, run, lines = self.drive(stop_batch=[self.ONE])
        (name, (verdict, text)), = [line for line in lines.items() if line[1][0] not in judge.HARMLESS]
        self.assertRegex(name, r"^read/\S+\+31$")
        self.assertEqual((verdict, text), ("stop", "stopped: something between two lists (none of them alone)"))
        self.assertIsNone(run.why)

    def test_a_cell_that_its_neighbor_ends_gets_its_own_answer(self):
        """The guilty one was made before it, and alone it does nothing bad."""
        behind = list(CELLS)[list(CELLS).index(self.ONE) + 1]
        fake, run, lines = self.drive(crash_next=[self.ONE])
        (name, (verdict, text)), = [line for line in lines.items() if line[1][0] not in judge.HARMLESS]
        self.assertRegex(name, rf"^{re.escape(behind)}\+\d+$")
        self.assertEqual((verdict, text), ("crash", "exit code -11, no last line (none of them alone)"))
        self.assertIn(behind, run.results)
        self.assertEqual((run.why, fake.processes), (None, 2))

    def test_a_busy_machine_makes_no_verdict(self):
        fake, run, lines = self.drive(slow=[self.ONE])
        self.assertEqual((self.found(lines), run.why), ({}, None))
        self.assertLessEqual(fake.processes, 5)
        # The same with a batch of one, and with a cell that is slow each time.
        fake, run, lines = self.drive(slow=[self.ONE], only=self.ONE)
        self.assertEqual((self.found(lines), run.why), ({}, None))
        fake, run, lines = self.drive(silent=[self.ONE], only=self.ONE)
        self.assertEqual((self.found(lines, self.ONE), run.why), ({self.ONE: "time"}, None))

    def test_each_cell_can_have_a_batch_of_its_own(self):
        """A lie that needs a neighbor does not show."""
        fake, run, lines = self.drive(alone=True, mixed=[self.ONE], stop_batch=[self.TWO], only="read/R8_")
        self.assertEqual((fake.processes, run.why, self.found(lines)), (1, None, {}))
        self.assertEqual({len(runs) for checks in run.results.values() for runs in checks.values()}, {1})

    def test_a_probe_that_returns_too_early(self):
        _, run, lines = self.drive(leave=[self.ONE])
        self.assertEqual(self.found(lines, self.ONE), {self.ONE: "stop"})
        fake, run, lines = self.drive(lazy=True, only="caps/")
        self.assertEqual((run.why, fake.processes, self.found(lines, "caps/16")), (None, 6, {"caps/16:3": "gap"}))
        fake, run, lines = self.drive(idle=True, only="caps/")
        self.assertEqual((run.why, fake.processes), ("the probe did no work: returned 0x0", 1))
        self.assertEqual({verdict for verdict, _ in lines.values()}, {"open"})

    def test_a_crash_behind_the_last_cell(self):
        fake, run, lines = self.drive(after=True, only="make/")
        self.assertEqual((run.why, fake.processes), (None, 1))
        self.assertEqual({name: verdict for name, (verdict, _) in lines.items()}, {f"{list(CELLS)[301]}+end": "crash"})

    def test_a_cell_without_a_word_has_a_line_and_does_not_run_for_ever(self):
        fake, run, lines = self.drive(mute=[self.ONE], short=[self.TWO])
        self.assertEqual(set(self.found(lines, self.ONE, self.TWO).values()), {"mute"})
        self.assertEqual((run.why, fake.processes), (None, 1))

    def test_lines_that_do_not_belong_there_change_nothing(self):
        noise = ["+ 0 caps/28", ". 9999 load", "~ 5 1", "* -1", "- 0 load bad=1/1", "nonsense", "", "= 0 raw 0x1 0x2 0x3"]
        _, run, lines = self.drive(noise=noise)
        self.assertEqual(self.found(lines), {})
        self.assertEqual(len(run.odd), len(noise) * math.ceil(len(cells.cells) / 32))

    def test_a_list_that_the_probe_does_not_take(self):
        fake, run, _ = self.drive(refuse="unknown field or word in read/R8_UNORM/2D")
        self.assertEqual((run.why, fake.processes), ("the probe gave up: unknown field or word in read/R8_UNORM/2D", 1))

    def test_a_gpu_that_does_not_come_back(self):
        fake, run, lines = self.drive(lost=[self.ONE], dead=True)
        self.assertEqual((run.why, fake.processes), ("the GPU does not answer any more", 2))
        self.assertEqual(lines[f"{self.FAR}:value"][0], "open")
        self.assertEqual([text for verdict, text in lines.values() if verdict == "lost"],
                         ["stopped: Vulkan submit returned -4 (not all tried alone)"])

    def test_the_time_and_the_stops_have_an_end(self):
        fake, run, lines = self.drive(seconds=4)
        self.assertEqual((run.why, fake.processes), ("the time is over", 0))
        fake, run, lines = self.drive(stops=4, crash=[cell[0] for cell in cells.cells[::50]])
        self.assertEqual((run.why, fake.processes, len(run.ends)), ("too many stops", 4, 3))

    def test_wrong_refused_and_left_out(self):
        clear, store = "clear/R16_FLOAT/2DA/rtv", "store/R16_UNORM/2D"
        fake, run, lines = self.drive(wrong=[clear], mixed=[self.ONE], refused=["draw/A8_UNORM/2D"], said=[store])
        found = self.found(lines, clear, self.ONE, "draw/A8_UNORM/2D", store)
        self.assertEqual({(name.split(":")[0], verdict) for name, verdict in found.items()},
                         {(clear, "wrong"), (self.ONE, "mixed"), ("draw/A8_UNORM/2D", "lie"), (store, "wrong")})
        self.assertIn("nobody can do store/R16_UNORM/2D", lines[f"{store}:store"][1])
        self.assertEqual(fake.processes, 1)

    def test_a_spoiled_run_repeats_nothing(self):
        _, run, _ = self.drive(spoil=1)
        self.assertEqual({len(runs) for checks in run.results.values() for runs in checks.values()}, {1})
        good = {f"{key}:{step}" for key, checks in run.results.items() for step, runs in checks.items() if runs[-1][0] == "."}
        self.assertFalse({name for name in good if not judge.VALUELESS.match(name)})


class TestTool(unittest.TestCase):
    """tools/check-matrix12 from its arguments to its exit code, with the fake one in place of Black."""

    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.expected = self.folder / "expected.txt"
        (self.folder / "probe").touch()

    def command(self, *args, output="run"):
        return [ROOT / "tools/check-matrix12", "--black", ROOT / "tools/tests/fake_matrix12.py", "--probe", self.folder / "probe",
                "--expected", self.expected, "--output", self.folder / output, *args]

    def run_tool(self, *args, output="run", **lies):
        done = subprocess.run(self.command(*args, output=output), env=os.environ | dict(MATRIX12_LIES=json.dumps(lies)), text=True,
                              capture_output=True, timeout=120)
        self.assertEqual(done.stderr, "")
        return done.returncode, done.stdout

    def result(self, output="run"):
        return [line.split("\t")[:2] for line in (self.folder / output / "result.txt").read_text().splitlines() if line[0] != "#"]

    def test_the_tablet_runs_one_job_in_its_turn(self):
        import contextlib
        import runpy
        from unittest.mock import Mock, patch

        device = Mock()
        device.tablet_lock.return_value = contextlib.nullcontext(device.check)
        device.shell.side_effect = ["/data/local/tmp/matrix12.a1234567\n", "", log("# alive=1 adapter=test", "+ 0 caps/1",
                                   "> 0 0", "= 0 raw 0x0 0x0 0,0,0 1", "~ 0 0", "returned 0x0") + "exit=0\n"]
        with patch.dict(sys.modules, steamroid=device), patch.object(sys, "argv", list(map(str, self.command("--serial", "tablet",
                "--cell", "caps/1")))), contextlib.redirect_stdout(io.StringIO()), self.assertRaises(SystemExit) as end:
            runpy.run_path(sys.argv[0], run_name="__main__")
        self.assertEqual(end.exception.code, 0)
        device.tablet_lock.assert_called_once_with("tablet")
        device.require_idle.assert_called_once_with("tablet")
        self.assertGreaterEqual(device.check.call_count, 1)
        self.assertEqual([Path(call.args[-1]).name for call in device.controller.call_args_list], ["black", "matrix12.exe", "cells.txt"])
        command = device.shell.call_args_list[2].args[1]
        self.assertIn("BLACK_GUEST_DEBUG=1", command)
        self.assertIn("timeout 75 ./black matrix12.exe", command)
        self.assertEqual(self.result(), [])

    def test_the_expected_list_decides_the_exit_code(self):
        only = "--cell", "make/*", "caps/*"
        code, text = self.run_tool(*only)
        self.assertEqual(code, 0, text)
        self.assertEqual(self.result(), [])
        code, text = self.run_tool(*only, crash=["make/28"], refused=["make/40"])
        self.assertEqual(code, 1, text)
        self.assertEqual(self.result(), [["make/28", "crash"], ["make/40:footprints", "gap"], ["make/40:sizes", "gap"]])
        self.assertEqual(self.run_tool(*only, "--update", crash=["make/28"], refused=["make/40"])[0], 0)
        self.assertEqual(self.run_tool(*only, crash=["make/28"], refused=["make/40"])[0], 0)
        code, text = self.run_tool(*only, crash=["make/28"])
        self.assertEqual(code, 1)
        self.assertRegex(text, r"right now: 2\n +gap make/40:footprints")
        # Another choice of cells says nothing about these two, and keeps them.
        self.assertEqual(self.run_tool("--cell", "caps/*")[0], 0)
        self.assertEqual(self.run_tool("--cell", "caps/*", "--update")[0], 0)
        self.assertIn("make/28\tcrash", self.expected.read_text())

    def test_a_silent_process_is_killed_and_the_rest_goes_on(self):
        code, text = self.run_tool("--cell", "make/*", "--jobs", "2", "--silence", "1", silent=["make/28"])
        self.assertEqual(code, 1, text)
        self.assertEqual(self.result(), [["make/28", "time"]])

    def test_what_is_open_goes_on_with_resume(self):
        code, text = self.run_tool("--cell", "caps/*", "--jobs", "1", "--stops", "1", crash=["caps/40"])
        self.assertEqual(code, 3, text)
        self.assertIn("too many stops", text)
        self.assertIn(["caps/41:raw", "open"], self.result())
        code, text = self.run_tool("--resume", crash=["caps/2", "caps/40"])  # The first one has its answer.
        self.assertEqual(code, 1, text)
        self.assertEqual(self.result(), [["caps/40", "crash"]])
        only = "--cell", "make/*"
        code, text = self.run_tool(*only, "--jobs", "1", "--stops", "1", output="batch", crash_list=["make/28"])
        self.assertEqual((code, self.result("batch")[0][1]), (3, "crash"), text)
        code, text = self.run_tool("--resume", output="batch", crash_list=["make/28"])
        self.assertEqual((code, self.result("batch")), (1, [["make/28", "crash"]]), text)

    def test_compare_names_what_changed(self):
        for output, lies in dict(old=dict(crash=["make/28"], refused=["make/40"]), new=dict(refused=["make/28", "make/41"])).items():
            self.run_tool("--cell", "make/2?", "make/4?", output=output, **lies)
        done = subprocess.run([ROOT / "tools/check-matrix12", "--compare", *(self.folder / name / "result.txt" for name in ("old", "new"))],
                              text=True, capture_output=True)
        self.assertEqual((done.returncode, done.stderr), (1, ""))
        self.assertRegex(done.stdout, r"right now: 2\n(.*\n)*new: 4\n(.*\n)*another verdict: 0")

    def test_an_answer_that_is_missing_or_cannot_be_read_is_never_a_success(self):
        only = "--cell", "read/R8_UNORM/*"
        self.assertEqual(self.run_tool(*only, "--update")[0], 0)
        for lie in ("mute", "short", "glued"):
            code, text = self.run_tool(*only, output=lie, **{lie: ["read/R8_UNORM/2D"]})
            self.assertEqual((code, {verdict for _, verdict in self.result(lie)}), (1, {"mute"}), text)
        self.assertIn("lines that do not fit its list", text)
        # Also when the list of the last time has the same.
        self.assertEqual(self.run_tool(*only, "--update", output="glued-update", glued=["read/R8_UNORM/2D"])[0], 1)
        self.assertEqual(self.run_tool(*only, output="glued-again", glued=["read/R8_UNORM/2D"])[0], 1)

    def test_a_group_alone_has_the_verdicts_of_the_whole_run(self):
        cell, optional = "draw/A8_UNORM/2D", "store/R16_UNORM/2D"
        lies = dict(refused=[cell], said=[optional])
        self.assertEqual(self.run_tool("--update", output="whole", **lies)[0], 0)
        self.assertIn(["draw/A8_UNORM/2D:write", "lie"], self.result("whole"))
        code, text = self.run_tool("--cell", cell, optional, **lies)
        self.assertEqual((code, dict(self.result())),
                         (0, {f"{cell}:write": "lie", f"{cell}:blend": "lie", f"{optional}:store": "wrong", f"{optional}:load": "wrong"}), text)

    def test_a_build_that_says_things_once_does_not_know_what_it_skipped(self):
        cell, old = "store/R16_UNORM/2D", self.folder / "black"
        old.write_text(f"#!/bin/sh\nexec {ROOT}/tools/tests/fake_matrix12.py\n")
        old.chmod(0o755)
        self.run_tool("--cell", cell, "--update", output="new", said=[cell])
        code, text = self.run_tool("--cell", cell, "--black", old, wrong=[cell])
        self.assertIn("does not know BLACK_NOTES=all", text)
        self.assertEqual(code, 0, text)
        self.assertIn([f"{cell}:store", "wrong"], self.result())

    def test_an_interrupted_run_keeps_its_answers(self):
        only = "--cell", "caps/*", "make/*"
        process = subprocess.Popen(self.command(*only, "--jobs", "1"), env=os.environ | dict(MATRIX12_LIES=json.dumps(dict(silent=["make/28"]))),
                                   stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
        logs = self.folder / "run"
        until = time.monotonic() + 60
        while not any("make/28" in path.read_text() for path in logs.glob("*.log")) and time.monotonic() < until:
            time.sleep(.1)
        process.send_signal(signal.SIGINT)
        text = process.communicate(timeout=60)[0]
        self.assertIn("--resume goes on", text)
        self.assertTrue((logs / "answers.json").is_file())
        self.assertIn("caps/1", json.loads((logs / "answers.json").read_text())["results"])
        code, text = self.run_tool("--resume")
        self.assertEqual((code, self.result()), (0, []), text)

    def test_a_spoiled_run_names_the_blind_checks(self):
        code, text = self.run_tool("--cell", "make/*", "--spoil", "1")
        self.assertEqual((code, "0 checks did not see a wrong value" in text), (0, True), text)
        code, text = self.run_tool("--cell", "make/28", "--spoil", "1", output="mute", mute=["make/28"])
        self.assertEqual(code, 1, text)


if __name__ == "__main__":
    unittest.main()
