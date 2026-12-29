"""Runs a list of cells to its end, in as many processes as that takes, whatever the probe and Black do meanwhile."""
from collections import Counter
import time
from types import SimpleNamespace

import cells
import judge

LEAST = 5  # Seconds. A shorter process would only start and end.
UNTRIED = "not all tried alone"  # Of a batch that ended a process when there was no time to find its guilty cell.


def alive(start):
    """Whether the GPU still answers: the probe with an empty list copies a few bytes and tells."""
    return judge.journal(start(cells.text([]), LEAST)[0], []).head.get("alive") == "1"


def nothing():
    """What a run has before it begins."""
    return SimpleNamespace(results={}, said={}, ends={}, why=None, odd=[], head={}, times=Counter(), processes=0)


def drive(todo, start, deadline, stops=40, seconds=60, spoil=0, alone=False, out=None):
    """start(text, seconds) runs one process with that cells.txt and returns its log and its exit code. With `alone` each
    cell has a batch of its own. Whoever gives `out` still has the answers when start raises something.

    results    {key: {check: [(mark, text), ...]}}, the last answer is the one of the cell alone
    said       {key: [line, ...]} what Black said about a cell
    ends       {key: (verdict, line)} of the cells that ended a process. KEY+31 is a batch that ended one although none of
               its cells does alone, KEY+end a process that ended badly behind that cell
    why        the reason when the list is not finished
    """
    out = out or nothing()
    known = {cell[0]: cell for cell in todo}
    suspects, broken, late = [], [], set()
    if alone:
        suspects, todo = todo, []
    while todo or suspects:
        length = int(min(seconds, deadline - time.monotonic()))
        if length < LEAST or not stops:
            out.why = "too many stops" if not stops else "the time is over"
            break
        asked = suspects + todo
        try:
            log, code = start(cells.text(todo, alone=suspects, seconds=length, spoil=spoil), length)
        except BaseException:
            seen = judge.journal(getattr(start, "interrupted", ""), asked)
            for key in seen.found.keys() - seen.once - set(seen.working):
                out.results[key] = seen.found[key]
                if key in seen.said:
                    out.said[key] = seen.said[key]
            raise
        seen, (end, last) = judge.journal(log, asked), judge.ending(log, code)
        out.processes += 1
        out.odd += seen.odd
        out.head |= seen.head
        out.times += seen.times
        for key, checks in seen.found.items():
            out.said.pop(key, None)
            for step, runs in checks.items():
                out.results.setdefault(key, {}).setdefault(step, []).extend(runs)
            out.results.setdefault(key, {})
        out.said |= seen.said
        working = set(seen.working)
        unsure = set() if spoil else seen.once
        done = seen.found.keys() - working - unsure
        if seen.refused and end != "returned":
            out.why = f"the probe gave up: {seen.refused}"
            break
        if seen.refused:
            out.odd.append(f"? {seen.refused}")
        if end == "returned" and working:
            end, last = "stop", f"{last} in the middle of its work"
        if not done and not unsure and not working:
            out.why = "the GPU does not answer" if seen.head.get("alive") == "0" else f"the probe did no work: {last}"
            break
        if end != "returned":
            stops -= 1
            if not working:
                out.ends[f"{seen.last}+end"] = end, last
            elif len(seen.batch) > 1:  # Any of them did it, also one that was made before. Each gets a batch of its own.
                broken.append((seen.batch, seen.working[0], end, last))
            elif end == "time" and not working <= late:  # A busy machine is slow. The second time it is the cell.
                late |= working
            else:
                out.ends[seen.working[0]] = end, last
        apart = {key for key, _, _ in suspects} | unsure | working | set(seen.batch)
        rest = [cell for cell in asked if cell[0] not in done and cell[0] not in out.ends]
        suspects, todo = ([cell for cell in rest if (cell[0] in apart) == which] for which in (True, False))
        suspects.sort(key=lambda cell: cell[0] not in working)
        if end in ("lost", "time") and not alive(start):
            out.why = "the GPU does not answer any more"
            break
    for keys, first, end, last in broken:
        if set(keys) & set(out.ends):
            continue
        tried = "none of them alone" if all(key in out.results for key in keys) else UNTRIED
        length = int(min(seconds, deadline - time.monotonic()))
        if end == "time" and tried != UNTRIED and length >= LEAST:
            log, code = start(cells.text([known[key] for key in keys], seconds=length, spoil=spoil), length)
            out.processes += 1
            if judge.ending(log, code)[0] == "returned" and not set(keys) - judge.journal(log, [known[key] for key in keys]).found.keys():
                continue
        out.ends[f"{first}+{len(keys) - 1}"] = end, f"{last} ({tried})"
    return out
