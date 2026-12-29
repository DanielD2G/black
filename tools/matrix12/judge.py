"""What the level obliges for each check of the matrix, what a run answered, and who is in the way when it fails."""
from collections import Counter
import re
import struct
from types import SimpleNamespace

from cells import DS, LETTER, formats

# Letter of formats.txt: its bit in Support1 of D3D12_FEATURE_FORMAT_SUPPORT, or in Support2 when it is negative.
# 4 and 8 are quality levels instead. C is TextureCube.
BITS = {"b": 1, "v": 2, "i": 4, "1": 0x10, "2": 0x20, "3": 0x40, "C": 0x80, "L": 0x100, "S": 0x200, "P": 0x400,
        "M": 0x1000, "T": 0x4000, "B": 0x8000, "D": 0x10000, "V": 0x40000, "N": 0x400000, "G": 0x800000, "U": 0x2000000,
        "H": 0x4000000, "A": -1, "X": -8, "R": -0x40, "O": -0x100}
READ = {"load": "L", "point": "S", "linear": "S", "gather": "G", "compare": "P", "gathercmp": "H"}
HOW = {"rtv": "T", "dsv": "D", "uav": "U", "typed": "b", "vertex": "v", "index": "i"}
# What each letter needs from the driver, in the letters of the last two columns of formats.txt.
IMAGE = {"L": "S", "S": "S", "G": "S", "P": "S", "H": "S", "T": "C", "B": "B", "D": "D", "U": "I", "R": "I", "A": "A", "X": "A"}
# A refusal is a good answer: heaps of tier 1, two sizes of targets, and what the documents leave open. Textures of the
# formats that name one plane of a depth format: Microsoft's page lists them, the specification only knows their views.
# 106 and 110 to 114 are for video, and the page lets them be a texture 2D.
OPTIONAL = re.compile(r"""caps/create-12_1:|read/view/(cast-|cube-at-face-3|2d-of-array)|draw/mrt/(two-sizes|unwritten-descriptor):
    |alias/(heap-0|(26-10|24-41|buffer-28)/.*):|buffer/(typed|raw|structured)-as-|state/stencil/without-stencil-format
    |state/(pass/reversed-range|create/cached-blob)|msaa/.*/(region-min|region-max|2x)|msaa/D.*:(min|max)
    |make/(21|22|46|47|106|11[0-4]):refused""", re.X)
# Only a refusal is a good answer, by the call that the cell is about.
REFUSED = {r"make/\d+:refused": "CreateCommittedResource", r"caps/create-12_2:": "", r"state/raster/conservative:": "CreateGraphicsPipelineState",
           r"behave/existing-heap:": "OpenExistingHeapFromAddress", r"alias/small-heap:": "CreatePlacedResource"}
# E_INVALIDARG, DXGI_ERROR_UNSUPPORTED and E_NOTIMPL say no. Any other code says that something broke.
NO = 0x80070057, 0x887a0004, 0x80004001
# Checks that compare no values, so that a spoiled one says nothing about them.
VALUELESS = re.compile(r"caps/|make/\d+:(sizes|refused)|state/raster/conservative:|behave/(existing-heap|release-after-execute):"
                       r"|alias/small-heap:|draw/mrt/other-format:")
# Those of them that only ask whether the process goes on.
LIVES = re.compile(r"behave/release-after-execute:|draw/mrt/other-format:")
# Words of the structures of CheckFeatureSupport that level 12_0 obliges, with their smallest value:
# logic operations, tiled resources 2, binding 2, typed loads; shader model 6.0; the level itself; root signatures of
# version 1.0; and addresses for one resource of 2 GiB, D3D12_REQ_RESOURCE_SIZE_IN_MEGABYTES_EXPRESSION_C_TERM.
OWED = {"OPTIONS": {1: 1, 3: 2, 4: 2, 6: 1}, "MODEL": {0: 0x60}, "LEVELS": {4: 0xc000}, "ROOTS": {0: 1}, "VA": {0: 31, 1: 31}}
REFUSAL = {"refused": "loose", "optional": "absent", "obliged": "gap"}  # What the wrong answer to each rule is called.
# Worst first.
VERDICTS = "crash lost time stop wrong mixed mute lie gap silent lived absent loose open".split()
HARMLESS = "silent lived absent loose open".split()


def letters(key, step, fields):
    """The format that a check stands on and the letters it needs. None for the checks that the level always obliges."""
    group = key.split("/")[0]
    how = fields.get("how") or fields.get("kind", "")
    form = fields.get("to") if group == "mips" and "to" in fields else fields.get("view", fields.get("res"))
    dim = LETTER.get(fields.get("vdim", fields.get("dim", "2D")), "")
    if group == "read":
        return form, READ[step] + dim
    if group == "clear":
        return form, HOW[how] + (dim or "b")
    if group == "draw" and form:
        return form, "T" + "B" * (step == "blend") + dim
    if group == "mips":
        return form, "S" + ("T" if key.endswith("draw") else "U") + dim
    if group == "msaa":
        if fields["flags"] == DS and step == "load":  # Through the view that has the depths as numbers.
            return form + 1, "N"
        kind = "D" if fields["flags"] == DS else "T"
        return form, kind + ("8" if fields["count"] == 8 else "4") + {"resolve": "V", "load": "N"}.get(step, "")
    if group == "store" or how in ("written", "atomic"):
        more = {"store": "", "load": "R", "exchange": "X"}.get(step, "A")
        return form, "U" + more + (dim if group == "store" else "b")
    if group == "buffer" and how in HOW:
        return form, HOW[how]
    return form, None


def rule(key, step, fields):
    """obliged, optional or refused: what the answer to this check should be on a device of level 12_0."""
    name = f"{key}:{step}"
    form, need = letters(key, step, fields)
    if OPTIONAL.match(name) or need and set(need) - set(formats[form].need) or step == "footprints" and not formats[form].need:
        return "optional"
    return "refused" if refusal(name) is not None else "obliged"


def refusal(name):
    """The call that has to refuse this check, or None."""
    return next((call for pattern, call in REFUSED.items() if re.match(pattern, name)), None)


def who(key, step, fields):
    """The driver, when its record lacks a feature that this check needs. Otherwise Black."""
    form, need = letters(key, step, fields)
    if step == "footprints":
        return "driver" if lacks(form, ("2D", ""), "-") else "black"
    if not need:
        return "driver" if key.startswith("copy/") and "y" in formats[form].image else "black"
    f = formats[form]
    if "b" in need or need in ("v", "i"):
        wants = need if need in ("v", "i") else "a" if set("AX") & set(need) else "s" if "U" in need else "u"
        return "black" if wants == "i" or wants in f.buffer else "driver"
    wants = {IMAGE[x] for x in need if x in IMAGE} | set("L" * (step == "linear"))
    return "driver" if wants - set(f.image) or "8" in need else "black"


# In the order of the digits that make/FORM:sizes gives. probes/matrix12/make.h asks in the same order.
SHAPES = [(dim, mips) for dim in "1D 1DA 2D 2DA CUBE CUBEA 3D".split() for mips in ("", ".mips")]
SHAPES += [("2D", samples) for samples in (".2x", ".4x", ".8x")]
SETS = {"-": 0, "R": 1, "D": 2, "U": 4, "RU": 5, "RS": 33, "RUS": 37, "DN": 10}  # D3D12_RESOURCE_FLAGS


def made(form, shape, flags):
    """The same three answers for one of the 17 x 8 textures that make/FORM asks for."""
    dim, more = shape
    members = [f for f in formats.values() if form in (f.id, f.parent)] if not formats[form].typed else [formats[form]]
    need, may = {x for f in members for x in f.need}, {x for f in members for x in f.may}
    samples = more.endswith("x")
    if "D" in flags and (dim == "3D" or set("US") & set(flags)) or samples and (set("US") & set(flags) or flags == "-"):
        return "refused"
    wants = {LETTER[dim]} | {{".mips": "M", ".4x": "4", ".8x": "8"}.get(more, LETTER[dim])}
    wants |= {{"R": "T"}.get(x, x) for x in flags if x in "RDU"}
    if wants - need:
        return "refused" if wants - need - may else "optional"
    # A depth format without its flag: Black refuses it, and no page says what Windows does.
    return "optional" if more == ".2x" or form in (20, 40, 45, 55) and "D" not in flags else "obliged"


def lacks(form, shape, flags):
    """Whether the driver's record explains why one of those textures is refused."""
    have = {x for f in formats.values() if form in (f.id, f.parent) for x in f.image}
    wants = {IMAGE[{"R": "T"}.get(x, x)] for x in flags if x in "RDU"} or {"S"}
    return shape[1] == ".8x" or bool(wants - have)


def answers(cell, step, mark, text):
    """Whether the text of an answer is one that this check can give."""
    key, _, fields = cell
    if mark == ".":
        return not text
    if mark == "-":
        return re.fullmatch(r"hr=0x[0-9a-f]+ \S.*|bad=[1-9]\d*/[1-9]\d* at=\S+ got=\S+ want=\S+", text) is not None
    if step == "raw":
        form = (r"0x[0-9a-f]+" if "level" in fields else r"0x[0-9a-f]+ 0x[0-9a-f]+ \d+,\d+,\d+ \d+" if "res" in fields
                else rf"0x[0-9a-f]+( 0x[0-9a-f]+){{{int(fields['bytes']) // 4 - 1}}}")
        return re.fullmatch(form + r"|hr=0x[0-9a-f]+", text) is not None
    if step == "sizes":
        return re.fullmatch(f"[0-4]{{{len(SHAPES) * len(SETS)}}}", text) is not None
    return key.startswith("state/bias/") and step == "depth" and re.fullmatch(r"[0-9a-f]{8}", text) is not None


def journal(log, asked):
    """What the log of one process says about the cells `asked`, in the order of its list.

    found    {key: {check: [(mark, text), ...]}} of the cells that were finished: two answers after a repetition
    said     the lines of Black that belong to a cell which ran alone
    once     the keys with wrong values in a batch that did not run again alone
    working  the keys that were at work when the log ends
    batch    those and the others of their batch
    odd      the lines of the probe that do not fit its list. Nothing is taken from them
    """
    out = SimpleNamespace(found={}, said={}, working=[], batch=[], odd=[], head={}, times=Counter(), refused=None, once=set(), last=None)
    batch, now, part = [], None, {}

    def number(word):
        return int(word) if word.isdecimal() and int(word) < len(asked) else None

    def take(mark, words):
        nonlocal batch, now, part
        text = " ".join(words)
        if mark == "#":
            out.head.update(re.findall(r"(\w+)=(.*?)(?= \w+=|$)", text))
        elif mark == "?":
            # A check that did not look at all of its values says so in the place of its answer.
            if not re.fullmatch(r"\d+ \S+ compared \d+ values and not \d+", text):
                out.refused = text
                return True
            i, step = number(words[0]), words[1]
            if i not in batch or step not in asked[i][1] or step in part.get(i, {}):
                return False
            part.setdefault(i, {})[step] = mark, text
        elif mark == "+" and len(words) == 2:
            i = number(words[0])
            if i is None or asked[i][0] != words[1] or i in batch:
                return False
            now = i
            batch.append(i)
            out.said.pop(words[1], None)  # It is made again, alone.
        elif mark == "*" and len(words) == 1 and number(words[0]) in batch:
            now = number(words[0])
        elif mark in (">", "!", "~") and len(words) >= 2 and batch and words[:2] == [str(batch[0]), str(batch[-1])]:
            now = batch[0] if len(batch) == 1 else None
            if mark == "~":
                for i in batch:
                    checks = out.found.setdefault(asked[i][0], {})
                    for step, answer in part.get(i, {}).items():
                        checks.setdefault(step, []).append(answer)
                    out.last = asked[i][0]
                    out.once.discard(out.last)
                    if len(batch) > 1 and any(answer[1].startswith("bad=") for answer in part.get(i, {}).values()):
                        out.once.add(out.last)
                out.times.update({name: int(n) for name, n in re.findall(r"(\w+)=(\d+)", text)})
                now, batch, part = None, [], {}
        elif mark in (".", "-", "=") and len(words) >= 2 and number(words[0]) in batch:
            i, step, text = number(words[0]), words[1], " ".join(words[2:])
            if step not in asked[i][1] or step in part.get(i, {}) or not answers(asked[i], step, mark, text):
                return False
            part.setdefault(i, {})[step] = mark, text
        else:
            return mark == "<" and len(words) == 1 and number(words[0]) is not None
        return True

    lines = log.splitlines()
    for index, line in enumerate(lines):
        spoken = re.match(r'guest debug "([^"]*)"$', line)
        if spoken:
            mark, *words = spoken[1].split(" ")
            if not take(mark, words):
                out.odd.append(line)
        elif "guest debug" in line:  # Another text in the same line, unless the process ended in the middle of it.
            if index + 1 != len(lines) or log.endswith("\n"):
                out.odd.append(line)
        elif now is not None and re.search(r"survey (skipped|refused)|rejected:|D3D12 misuse", line):
            out.said.setdefault(asked[now][0], []).append(line)
    out.batch = [asked[i][0] for i in batch]
    out.working = out.batch if now is None else [asked[now][0]]
    return out


def ending(log, code):
    """returned, crash, lost, time or stop, and the line that says it."""
    last = (re.findall(r"^(?:returned 0x|stopped: ).*$", log, re.M) or ["no last line"])[-1]
    if re.search(r'^guest debug "! ', log, re.M):
        return "time", "a fence never came"
    if code == 124:
        return "time", f"the process did not end in time, {last}"
    if last == "returned 0x0" and not code:
        return "returned", last
    if last.startswith("stopped: "):
        return "lost" if last.endswith("returned -4") else "time" if last.endswith("returned 2") else "stop", last
    if last.startswith("returned 0x") and last != "returned 0x0":
        return "stop", last
    return "crash", f"exit code {code}, {last}"


def promises(text):
    """The letters that Support1, Support2 and the quality levels of caps/FORMAT announce: 0x5f3 0xc0 1,1,0 1."""
    if text.startswith("hr="):
        return set()
    one, two, levels = text.split()[:3]
    found = {x for x, bit in BITS.items() if (int(one, 0) & bit if bit > 0 else int(two, 0) & -bit)}
    return found | {x for x, n in zip("48", levels.split(",")[1:]) if n != "0"}


def announced(key, text, want):
    """A line for each raw answer about the device that is not enough."""
    what, name = key.split("/")[1], f"{key}:raw"
    if what.startswith("create-"):
        if (int(text, 0) > 1) != (want == "refused"):
            yield name, REFUSAL[want], text
        elif want == "refused" and int(text, 0) not in NO:
            yield name, "wrong", f"{text}: not a refusal"
    elif text.startswith("hr="):
        # Any device has to know its formats. A structure can be newer than the runtime.
        if what in OWED or what.isdecimal() and int(what) in formats and formats[int(what)].need:
            yield name, "gap", text
        elif not what.isdecimal():
            yield name, "absent", text
    else:
        for i, least in OWED.get(what, {}).items():
            if int(text.split()[i], 0) < least:
                yield f"{name}.{i}", "gap", f"{text.split()[i]}, at least {least:#x}"


def verdicts(chosen, results, said, ends):
    """A line (check, verdict, who, text) for each answer that is not right. `ends` has the cells that ended a process."""
    asked = {int(key[5:]): promises(checks["raw"][-1][1]) for key, checks in results.items()
             if key.startswith("caps/") and key[5:].isdecimal() and "raw" in checks and checks["raw"][-1][0] == "="}
    used = {}  # Whether every check of a format that needs a letter is right.
    for key in ends.keys() - {key for key, _, _ in chosen}:  # A whole batch.
        yield key, ends[key][0], "black", ends[key][1]
    for key, steps, fields in chosen:
        if key in ends:
            yield key, ends[key][0], "black", ends[key][1]
            continue
        for step in steps:
            name, runs = f"{key}:{step}", results.get(key, {}).get(step)
            if not runs and key not in results:
                yield name, "open", "", ""
                continue
            (mark, text), want = runs[-1] if runs else ("?", "finished without an answer"), rule(key, step, fields)
            form, need = letters(key, step, fields)
            if mark == "?":
                used |= {(form, letter): False for letter in need or ""}
                yield name, "mute", "probe", text
                continue
            if key.startswith("caps/"):
                for one, verdict, words in announced(key, text, want):
                    yield one, verdict, "black", words
                continue
            if step == "sizes" and mark == "=":
                for i, digit in enumerate(text):
                    shape, flags = SHAPES[i // len(SETS)], list(SETS)[i % len(SETS)]
                    want = made(form, shape, flags)
                    if digit in "34":
                        yield f"make/{form}:{shape[0]}{shape[1]}.{flags}", "wrong", "black", f"answer {digit}, not a refusal"
                    elif (digit == "0") == (want == "refused"):
                        blocked = want != "refused" and lacks(form, shape, flags)
                        yield (f"make/{form}:{shape[0]}{shape[1]}.{flags}", REFUSAL[want], "driver" if blocked else "black",
                               f"answer {digit}")
                continue
            if mark == "=":  # The bias of a depth format: how much one step of the constant counts.
                step_size = struct.unpack("<f", struct.pack("<I", int(text, 16)))[0]
                mark, text = ("." if abs(step_size - 1) < .02 else "-"), f"bad=1/1 the constant counts {step_size:g} times"
            for letter in need or "":
                used[form, letter] = used.get((form, letter), True) and mark == "."
            if mark == ".":
                if want == "refused":
                    yield name, "loose", "black", "accepted"
                elif runs[0][0] == "-":
                    yield name, "mixed", "black", runs[0][1]
                elif LIVES.match(name):
                    yield name, "lived", "", "; ".join(["compares nothing", *said.get(key, [])])
                continue
            code, call = re.match(r"hr=(\S+) (.*)", text).groups() if text.startswith("hr=") else (None, "")
            polite = code and int(code, 0) in NO
            if want == "refused" and polite and call == refusal(name):
                continue
            # A note belongs to the whole cell. It cannot excuse wrong values of any one check.
            announces = need and form in asked and set(need) <= asked[form]
            if code == "0x0":
                verdict, text = "wrong", f"{text}: a success without an object"
            elif want == "refused":
                verdict, text = "wrong", f"{text}: not the refusal of {refusal(name)}"
            elif not code:
                verdict = "wrong"
            elif not polite:
                verdict = "gap"
            else:
                verdict = "lie" if announces and not OPTIONAL.match(name) else REFUSAL[want]
            yield name, verdict, who(key, step, fields), "; ".join([text, *said.get(key, [])])
    for form, has in sorted(asked.items()):
        for letter in formats[form].need if form in formats else "":
            if letter not in has:
                blocked = letter == "8" or letter in IMAGE and IMAGE[letter] not in formats[form].image and not used.get((form, letter))
                yield (f"caps/{form}:{letter}", "silent" if used.get((form, letter)) else "gap", "driver" if blocked else "black",
                       f"{formats[form].name}, not announced")


def of_letter(name):
    """Whether this is a line about an announcement. Its verdict depends on all cells of the format."""
    return re.fullmatch(r"caps/\d+:.", name) is not None


def right(chosen, lines):
    """How many checks of each group have no line. A raw answer that has several counts once."""
    names = {name for name, *_ in lines if not of_letter(name)}
    keys = {name.split(":")[0] for name in names}
    count = Counter()
    for key, steps, _ in chosen:
        bad = {name for name in names if name.split(":")[0] == key} if key in keys else ()
        for step in steps:
            count[key.split("/")[0]] += not any(name in (key, f"{key}:{step}") or step == "raw" and name.startswith(f"{key}:raw.") or
                                                step == "sizes" and name.split(":")[1] not in steps for name in bad)
    return count


def tables(chosen, lines):
    """Verdicts by group and by family of formats, to see one cause behind many lines."""
    groups, families = Counter(), Counter()
    parents = {key: formats[form].parent for key, _, fields in chosen
               for form in [fields.get("view", fields.get("res"))] if form in formats}
    for name, verdict, _, _ in lines:
        key = name.split(":")[0]
        groups[key.split("/")[0], verdict] += 1
        families[formats[parents[key]].name if key in parents else "-", verdict] += 1
    return groups, families
