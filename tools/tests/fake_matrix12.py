#!/usr/bin/env python3
"""Plays probes/matrix12 and Black together for tools/check-matrix12, and lies as it is told.

As a program it stands in for Black with BLACK_NOTES: it reads cells.txt in its folder, and MATRIX12_LIES has the lies as JSON.
"""
import json
import os
from pathlib import Path
import sys
import time

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "matrix12"))
import cells
import judge

FIELDS = {key: fields for key, _, fields in cells.cells}


class End(Exception):
    """The process ends here, with these last lines and this exit code."""


def support(form):
    """What a device announces that has all that the level obliges. It does not announce volumes of format 16."""
    need = cells.formats[form].need if form in cells.formats else ""
    bits = {letter: judge.BITS[letter] for letter in need if letter in judge.BITS and (form, letter) != (16, "3")}
    one, two = (sum(sign * bit for bit in bits.values() if sign * bit > 0) for sign in (1, -1))
    return f"{one:#x} {two:#x} 1,{int('4' in need)},{int('8' in need)} 1"


def answer(key, step):
    """The answer of a good device."""
    fields = FIELDS[key]
    if key.startswith("caps/"):
        if "level" in fields:
            return "= " + ("0x887a0004" if judge.rule(key, step, fields) == "refused" else "0x1")
        return "= " + (support(fields["res"]) if "res" in fields else " ".join(["0xc000"] * (int(fields["bytes"]) // 4)))
    if step == "sizes":
        return "= " + "".join("2" if judge.made(fields["res"], shape, flags) == "refused" else "0"
                              for shape in judge.SHAPES for flags in judge.SETS)
    if judge.rule(key, step, fields) == "refused":
        return f"- hr=0x80070057 {judge.refusal(f'{key}:{step}')}"
    return "= 3f800000" if key.startswith("state/bias/") and step == "depth" and key.endswith(("-constant", "-negative")) else ". "


class Fake:
    """Each lie names cells, unless the text says something else.

    crash        ends the process while the cell is made          silent   says nothing more, and never ends
    crash_again  the same, but only when it is repeated           hang     the fence never comes
    crash_next   ends it while the next cell of its batch is made slow     the same as silent, but only the first time
    crash_list   ends it while the lists of its batch run         lost     the device is lost. With `dead` it stays so
    stop_batch   Black stops the batch of the cell, not it alone  cut      killed in the middle of a line
    wrong        wrong values    mixed  only in a batch           refused  a call fails     said  Black left something out
    leave        returns 0 in the middle of the batch             mute     finishes the cell without a word about it
    short        says that it did not look at all values          glued    an answer with another text behind it
    lazy         every process returns behind its first batch     idle     every process returns at once
    after        crashes when all is done                         refuse   the text with which it gives its list back
    noise        lines that do not belong there, in each batch"""

    CELLS = """crash crash_again crash_next crash_list silent slow hang lost stop_batch cut wrong mixed refused said leave mute
        short glued""".split()

    def __init__(self, dead=False, lazy=False, idle=False, after=False, refuse="", noise=(), **lies):
        assert set(lies) <= set(self.CELLS), lies
        self.lies = {name: set(lies.get(name, ())) for name in self.CELLS}
        self.dead, self.lazy, self.idle, self.after, self.refuse, self.noise = dead, lazy, idle, after, refuse, noise
        self.gone, self.processes, self.keys, self.out = False, 0, [], None

    def __call__(self, text, seconds):
        lines = []
        code = self.play(text, lines.append)
        return "".join(f"{line}\n" for line in lines), code

    def say(self, text):
        self.out(f'guest debug "{text}"')

    def play(self, text, out):
        """Sends the lines of one process to `out` and returns its exit code."""
        self.processes, self.out = self.processes + 1, out
        batches, size, room, count, spoil = [], 32, 0, 0, 0
        for line in text.splitlines():
            what, more, *_ = line.split(" ")
            if what == "batch":
                size, room = int(more), 0
            elif what == "spoil":
                spoil = int(more)
            elif "/" in what:
                if not room:
                    batches.append([])
                    room = size
                batches[-1].append((count, what, more.split(",")))
                room, count = room - 1, count + 1
        self.keys.append([key for batch in batches for _, key, _ in batch])
        out("target/matrix12.exe")
        try:
            if self.refuse:
                self.say(f"? {self.refuse}")
                raise End(["stopped: guest exit 3"], 1)
            self.say(f"# level=0xc000 cells={count} spoil={spoil} alive={int(not self.gone)} adapter=A fake one")
            if not self.gone and not self.idle:
                for batch in batches[:1] if self.lazy else batches:
                    self.batch(batch, spoil, False)
            if self.after and count:
                raise End([], -11)
        except End as end:
            for line in end.args[0]:
                out(line)
            return end.args[1]
        out("returned 0x0")
        return 0

    def batch(self, batch, spoil, again):
        def has(name):
            return any(key in self.lies[name] for _, key, _ in batch)

        first, last = batch[0][0], batch[-1][0]
        for i, (number, key, _) in enumerate(batch):
            self.say(f"+ {number} {key}")
            if i and batch[i - 1][1] in self.lies["crash_next"]:
                raise End([], -11)
            if key in self.lies["slow"]:
                self.lies["slow"].remove(key)
                raise End([], 124)
            if key in self.lies["crash"] or again and key in self.lies["crash_again"]:
                raise End([], -11)
            if key in self.lies["silent"]:
                raise End([], 124)
            if key in self.lies["said"]:
                self.out(f"compat survey skipped D3D12 draw: nobody can do {key}")
        for number, _, _ in batch:
            self.say(f"* {number}")
        self.say(f"> {first} {last}")
        if has("crash_list"):
            raise End([], -6)
        if has("lost"):
            self.gone = self.dead
            raise End(["stopped: Vulkan submit returned -4"], 1)
        if has("hang"):
            self.say(f"! {first} {last}")
            raise End(["returned 0x0"], 0)
        if has("stop_batch") and len(batch) > 1:
            raise End(["stopped: something between two lists"], 1)
        if has("cut"):
            raise End(['guest debug ". 1'], -9)
        for line in self.noise:
            self.say(line)
        bad = []
        for number, key, steps in batch:
            wrong = key in self.lies["wrong"] | self.lies["said"] or key in self.lies["mixed"] and len(batch) > 1
            bad += [(number, key, steps)] * wrong
            for step in steps if key not in self.lies["mute"] else ():
                mark, text = answer(key, step).split(" ", 1)
                if key in self.lies["refused"]:
                    mark, text = "-", "hr=0x80070057 CreateSomething"
                elif wrong or spoil and not judge.VALUELESS.match(f"{key}:{step}") and mark == ".":
                    mark, text = "-", "bad=3/256 at=1,2,0,0,0 got=3f000000 want=3e800000"
                if key in self.lies["short"]:
                    mark, text = "?", "compared 255 values and not 256"
                said = f"{mark} {number} {step} {text}".rstrip()
                if key in self.lies["glued"]:
                    self.out(f'guest debug "{said}"compat something of another thread')
                else:
                    self.say(said)
        if has("leave"):
            raise End(["returned 0x0"], 0)
        self.say(f"~ {first} {last} make=1 record=1 gpu=1 check=1 pipelines=0 pipeline_us=0")
        for one in bad if len(batch) > 1 and not spoil else ():
            self.batch([one], spoil, True)


if __name__ == "__main__":
    fake = Fake(**json.loads(os.environ.get("MATRIX12_LIES", "{}")))
    code = fake.play(Path("cells.txt").read_text(), lambda line: print(line, flush=True))
    if code == 124:
        time.sleep(600)
    if code < 0:
        os.kill(os.getpid(), -code)
    sys.exit(code)
