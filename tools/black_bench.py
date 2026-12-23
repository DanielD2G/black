"""Shared pad replay and Present-window validation for the game and the x64 probe."""

from collections import Counter
import hashlib
from pathlib import Path
import re
from typing import NamedTuple

PROPOSAL = Path(__file__).resolve().parent / "bench/hades-proposed.pad"
PHASES = ("menu", "slot", "erebo", "route", "end")
FLAGS = dict(BLACK_LOAD_STATS="1", BLACK_LOAD_THREADS="1", BLACK_TIER2_STATS="1",
             BLACK_EXPERIMENTAL_D3D12="1", BLACK_EXPERIMENTAL_AVX="1")


class Event(NamedTuple):
    ms: int
    phase: str
    buttons: int
    x: int
    y: int


def read(path=PROPOSAL, *, quick=False):
    with Path(path).open("rb") as stream:
        raw = stream.read((4 << 20) + 1)
    if len(raw) > 4 << 20 or not raw.isascii():
        raise ValueError("expected an ASCII pad replay of at most 4 MiB")
    events, phases = [], []
    for i, line in enumerate(raw.decode().splitlines()):
        match = re.fullmatch(r"([0-9]{1,7}) ([a-z]+) ([0-9]{1,5}) (-?[0-9]{1,5}) (-?[0-9]{1,5})", line)
        if not match or i >= 65536:
            raise ValueError(f"invalid pad replay row {i + 1}")
        ms, phase, buttons, x, y = match.groups()
        event = Event(int(ms), phase, int(buttons), int(x), int(y))
        if (event.buttons > 65535 or not -32768 <= event.x <= 32767 or not -32768 <= event.y <= 32767
                or (events and (events[-1].ms > event.ms or events[-1].phase == "end"))):
            raise ValueError(f"invalid pad state or time at row {i + 1}")
        if not phases or phases[-1] != phase:
            phases.append(phase)
        events.append(event)
    if (tuple(phases) != PHASES or events[0].ms != 0 or events[-1][2:] != (0, 0, 0)
            or events[-1].ms - next(e.ms for e in events if e.phase == "route") != 45000):
        raise ValueError("expected 0 menu, slot, erebo, route for 45000 ms, then neutral end")
    if quick:
        return [e._replace(ms=i * 200) for i, e in enumerate(events)]
    return events


def encode(events):
    return "".join(" ".join(map(str, e)) + "\n" for e in events).encode("ascii")


def digest(events):
    return hashlib.sha256(encode(events)).hexdigest()


def boundaries(lines, events):
    inputs, phases, complete = [], [], []
    for line in lines:
        if line.startswith("compat bench input="):
            match = re.fullmatch(r"compat bench input=(\d+) ms=(\d+)", line)
            if not match or int(match[1]) != len(inputs):
                raise ValueError("unexpected benchmark input index")
            inputs.append(int(match[2]))
        elif line.startswith("compat bench phase="):
            match = re.fullmatch(r"compat bench phase=([a-z]+) ms=(\d+) count=(\d+) elapsed_us=(\d+)", line)
            if not match:
                raise ValueError("invalid phase boundary")
            phases.append((match[1], *map(int, match.groups()[1:])))
        elif line.startswith("compat bench complete="):
            complete.append(line)
    if (tuple(p[0] for p in phases) != PHASES or len(inputs) != len(events)
            or complete != [f"compat bench complete=1 count={phases[-1][2]}"]):
        raise ValueError("incomplete benchmark phases, inputs or final Present")
    if (any(b < a for a, b in zip(inputs, inputs[1:]))
            or any(actual < event.ms for actual, event in zip(inputs, events))
            or phases[0][2] != 1 or any(a[2] >= b[2] for a, b in zip(phases, phases[1:]))):
        raise ValueError("invalid benchmark timing or skipped phase")
    for phase, ms, _, _ in phases:
        if ms != inputs[next(i for i, event in enumerate(events) if event.phase == phase)]:
            raise ValueError("phase and input time disagree")
    if any(a == b and left[2:] != right[2:] and left.ms != right.ms
           for a, b, left, right in zip(inputs, inputs[1:], events, events[1:])):
        raise ValueError("distinct scheduled input states were skipped between Presents")
    return phases, max(actual - e.ms for actual, e in zip(inputs, events))


def fields(line):
    pairs = re.findall(r"\b(\w+)=(-?\d+)\b", line)
    data = {key: int(value) for key, value in pairs}
    if len(data) != len(pairs):
        raise ValueError("duplicate counter")
    return data


def summary(output, events, *, probe=False):
    lines = output.splitlines()
    if "returned 0x0" not in lines or "[Black] report omitted middle lines" in lines:
        raise ValueError("incomplete benchmark report or unexpected guest return value")
    if probe and 'guest debug "bench pad verified"' not in lines:
        raise ValueError("x64 probe did not confirm the expected pad sequence")
    phases, late = boundaries(lines, events)
    start, end = phases[-2][2], phases[-1][2]
    windows, timing, cpu, detailed, imports = {}, {}, {}, {}, {}
    totals = Counter()
    for line in lines:
        if not line.startswith(("compat frame12 ", "compat pacing12 ", "compat cpu12 ",
                                "compat cpu_ns12 ", "compat imports12 ", "compat links12 ",
                                "compat exits12 ")):
            continue
        # An interrupted list may include counters from another writer.
        data = fields(line.partition(" us=[")[0] if line.startswith("compat pacing12 ") else line)
        count = data.pop("count", 0)
        if not start < count <= end:
            continue
        kind = line.split()[1]
        if kind == "cpu_ns12":
            part = detailed.setdefault(count, {})
            if not data or part.keys() & data.keys():
                raise ValueError("invalid split CPU window")
            part.update(data)
        elif kind in ("links12", "exits12"):
            totals.update({kind + "_" + key: n for key, n in data.items()})
        else:
            target = {"frame12": windows, "pacing12": timing, "cpu12": cpu, "imports12": imports}[kind]
            if count in target:
                raise ValueError("duplicate benchmark window")
            target[count] = data
            if kind == "pacing12":
                match = re.fullmatch(r"compat pacing12 count=\d+ us=\[([0-9]+(?:, [0-9]+)*)\]", line)
                if not match and (probe or " us=[" not in line or line.endswith("]")):
                    raise ValueError("invalid frame intervals")
                timing[count] = list(map(int, match[1].split(", "))) if match else None
    if (not windows or windows.keys() != timing.keys() or cpu.keys() != windows.keys()
            or (imports and imports.keys() != windows.keys()) or not detailed.keys() <= cpu.keys()):
        raise ValueError("missing frame, pacing, CPU or import windows")
    last, intervals, threads = start, [], Counter()
    duration = discarded = 0
    for count, window in windows.items():
        chunk = timing[count]
        size, wall = window.get("n", 0), window.get("wall_us", 0)
        if size <= 0 or count - last != size or wall <= 0:
            raise ValueError("non-contiguous or inconsistent frame intervals")
        if chunk is None:
            discarded += 1
        elif len(chunk) != size or sum(chunk) != wall:
            raise ValueError("inconsistent frame intervals")
        else:
            intervals.extend(chunk)
        duration += wall
        last = count
        row = cpu[count]
        ns = row.pop("ns", -1)
        hosts = row.pop("hosts", 1)
        work = detailed.get(count, row)
        if (hosts < 1 or (hosts == 1 and ns // 1000 != window.get("cpu_us"))
                or any(not re.fullmatch(r"t[0-9]+", k) or v < 0 for k, v in work.items())
                or sum(work.values()) > ns or (count in detailed and sum(work.values()) != ns)):
            raise ValueError("inconsistent per-thread CPU time")
        threads.update(work)
        if sum(work.values()) != ns:
            threads["other"] += ns - sum(work.values())
        if imports:
            calls = imports[count]
            if (set(calls) != {"fast", "dispatcher", "sleep"} or min(calls.values()) < 0
                    or calls["fast"] + calls["dispatcher"] != window.get("imports")):
                raise ValueError("inconsistent fast import counters")
            totals.update({"imports_" + k: v for k, v in calls.items()})
        totals.update({k: v for k, v in window.items() if k in ("steps", "blocks", "host", "imports", "compiled", "jit_us")})
    if last != end or abs(duration - (phases[-1][1] - phases[-2][1]) * 1000) > 2000 + len(windows):
        raise ValueError("route time does not match Present boundaries")
    n = end - start
    result = [f"startup_ms={phases[0][3]/1000:.3f}", f"route_start_ms={phases[-2][1]}",
              f"route_ms={duration/1000:.3f}", f"max_input_late_ms={late}", f"frames={n}",
              f"fps={1e6*n/duration:.3f}"]
    if discarded:
        result.extend([f"pacing_discarded={discarded}", "percentiles=unavailable"])
    else:
        intervals.sort()
        result.extend(f"p{p}_ms={intervals[(p*n-1)//100]/1000:.3f}" for p in (95, 99))
    result.extend(f"cpu_ms_{k}={v/1e6:.3f}" for k, v in sorted(threads.items()))
    result.append("input=guest_verified" if probe else "input=applied scene_unverified=1")
    result.extend(f"{k}={v}" for k, v in sorted(totals.items()))
    return "bench " + " ".join(result)


def process_metrics(output):
    """Process-wide counters, separate from the route's Present windows."""
    for pattern in (r"threads=\d+ switches=\d+ active_tid=\d+", r"parallel_invocations=\d+ parallel_peak=\d+",
                    r"parallel_batches=\d+ parallel_blocks=\d+ parallel_peak=\d+ parallel_rejected=\d+ "
                    r"parallel_cpu_ns=\d+ parallel_wall_ns=\d+"):
        match = re.search("^" + pattern + "$", output, re.M)
        if match:
            yield match[0].replace(" switches=", " guest_switches=")
    rows = re.findall(r"^tier2 guest=(\d+) arm=(\d+) compile_ns=(\d+) executed=(\d+) fallback=(\d+)(?: cached=\d+)? cuts=", output, re.M)
    for key, column in zip(("guest", "arm", "compile_ns", "executed", "fallback"), zip(*rows)):
        yield f"tier2_{key}={sum(map(int, column))}"


RUNTIME_SWITCHES = (
    "BLACK_PARALLEL", "BLACK_NATIVE_CRT",
    "BLACK_FAST_CV", "BLACK_FAST_WAITS", "BLACK_FAST_ALIGNED", "BLACK_AUDIO_DIRECT", "BLACK_FAST_MATH",
    "BLACK_FAST_SITES", "BLACK_WORLD_FIFO", "BLACK_FAST_COPY_DESCRIPTORS", "BLACK_FAST_CLEAR_DEPTH",
    "BLACK_FAST_REGISTRY", "BLACK_FAST_STRSTR",
    "BLACK_FAST_SETJMP", "BLACK_SHARED_BLOCKS", "BLACK_GPU_STATS", "BLACK_GPU_FRAGMENTS", "BLACK_SERIAL_FRAMES11",
    "BLACK_D3D12_STATS", "BLACK_PIPELINE_STATS", "BLACK_TIGHT_UPLOADS",
    "BLACK_FAST_SITE_PAIRS", "BLACK_FAST_LARGE_BLOCKS", "BLACK_FAST_CURSOR",
    "BLACK_PACING", "BLACK_DEFER_GPU", "BLACK_PRESENT_STATS", "BLACK_PROFILE_PDATA",
    "BLACK_TILE_READ12", "BLACK_TILE_COPY12", "BLACK_TILE_RESOLVE12", "BLACK_TILE_DEPTH12",
    "BLACK_PIPELINE_PRELOAD", "BLACK_DIRECT_PRESENT12",
    "BLACK_N2_PARALLEL", "BLACK_TSO_ALIGNED", "BLACK_N2_FLAGS", "BLACK_N2_LOOPS", "BLACK_FORMAT_LIST12", "BLACK_STEAM_WINDOW",
    "BLACK_PERF", "BLACK_FRAME_USAGE", "BLACK_LOAD_DETAIL", "BLACK_WORLD_SITES", "BLACK_FLAT",
    "BLACK_CODE_REGION", "BLACK_CODE_HUGE", "BLACK_GPU_EXAM", "BLACK_DEPTH_FIRST11",
    "BLACK_EXCHANGE12", "BLACK_SETS12", "BLACK_KEEP_DEPTH12", "BLACK_JOIN_PASSES12", "BLACK_GATHER_PASSES12",
    "BLACK_DROP_COLOR12", "BLACK_BOUNDED12",
    "BLACK_LOOSE_STRIDES12", "BLACK_ANY_VIEWS12", "BLACK_DRAWN12", "BLACK_CONVERT12",
    "BLACK_HELD12", "BLACK_ARRIVE12", "BLACK_PROMPT12", "BLACK_FEED12", "BLACK_PACE12", "BLACK_AHEAD12",
    "BLACK_UNTILED12", "BLACK_LONE_GROUPS12", "BLACK_TRIAL12", "BLACK_IMAGE_STATS", "BLACK_ONE_HEAP_SET12", "BLACK_ASYNC12", "BLACK_TIMELINE12", "BLACK_QUEUE12", "BLACK_MERGE_SUBMITS", "BLACK_MERGE_BARRIERS", "BLACK_PLACED_UPLOADS", "BLACK_DIRECTORY12",
    "BLACK_FREE_ORDER", "BLACK_KEEP_COLORS12", "BLACK_NARROW_BARRIERS12", "BLACK_SHARED_STRAIGHT12",
    "BLACK_WAVE_CONSTANT12", "BLACK_WAVE_REQUIRED12", "BLACK_WORD_RUNS12", "BLACK_SKIP12", "BLACK_FLAT_MAP12", "BLACK_INDEX_LIMIT12",
    "BLACK_DIRECT_SAMPLERS12", "BLACK_DIRECT_IMAGES12", "BLACK_UPLOAD_STAMP12", "BLACK_KEEP_SETS12", "BLACK_POOL_SETS12",
    "BLACK_PSO_JOBS12", "BLACK_SHARE12", "BLACK_KNOWN12", "BLACK_CHECK_IMAGES12",
    "BLACK_FAST_STDIO", "BLACK_FAST_PARSE", "BLACK_WORLD_SPIN",
    "BLACK_WORLD_FRAMES", "BLACK_TILE_SCOPE12", "BLACK_PIPELINE_LIBRARY", "BLACK_VULKAN_LEGACY", "BLACK_AOT",
    "BLACK_AOT_PROGRESS", "BLACK_TIER2_TRANSITIONS", "BLACK_STRICT_IMPORTS",
)


def ignored_options(env, *readers):
    """The switches that no reader names. The game would run without them and look like a measurement."""
    known = set(re.findall(r"BLACK_[A-Z0-9_]+", "".join(Path(path).read_text() for path in (__file__, *readers))))
    return sorted(key for key in env if key.startswith("BLACK_") and key not in known)


def runtime_options(env):
    lines = []
    patterns = {
        "BLACK_AFFINITY": "auto|off|prime|one|rest|any|[01]",
        "BLACK_TIER2": r"eager|0|[1-9][0-9]{0,18}",
        "BLACK_TSO": "[01]|full",
        "BLACK_RELAY": "[01]|always",
        "BLACK_PIPELINE_THREADS": "[0-2]",
        "BLACK_HEAP_TRACE": "1",  # any value turns it on
        "BLACK_PERF_HZ": r"[1-9][0-9]{0,3}",
        "BLACK_PERF_MS": r"[1-9][0-9]{0,4}",
        "BLACK_FRAME_SLOTS": "[3-5]",
        "BLACK_KEEP_PIPELINES": r"[0-9]{1,5}",
        "BLACK_LIVE_PIPELINES": r"[0-9]{1,5}(,[0-9]{1,6})?",
        "BLACK_GPU_OPS": "[0-9a-z]{1,16}(,[0-9a-z]{1,16}){0,31}",
        "BLACK_GPU_SPANS": "[0-9]{1,3}",
        "BLACK_SHADER_DUMP_ONLY": "[0-9a-f]{8}(,[0-9a-f]{8})*",
        "BLACK_DEPTH_PRIME11": "[0-3]",
        "BLACK_DEPTH_SEED11": "[0-3]",
        "BLACK_UNIFORM_CHECK": "gpu|shader|both",
        "BLACK_UNROLL11": "[01]",
        "BLACK_JIT_MAP": "jit[.]map",
        "BLACK_PROCESSORS": "[1-9][0-9]?",
        "BLACK_FAST_OBJECTS": "[01]",
        "BLACK_FAST_ADDRESS": "[01]",
        "BLACK_FAST_GLANCES": "[01]",
        "BLACK_FAST_BACKTRACE": "[01]",
        "BLACK_FAST_SHARED_FILES": "[01]",
        "BLACK_RECORD_THREAD11": "[0-2]",
        **dict.fromkeys(RUNTIME_SWITCHES, "[01]"),
    }
    if "BLACK_TARGET_FPS" in env:
        rate = env["BLACK_TARGET_FPS"]
        if rate != "0" and (not re.fullmatch("[1-9][0-9]{1,2}", rate) or not 24 <= int(rate) <= 240):
            raise ValueError("invalid BLACK_TARGET_FPS")
        lines.append(f"export BLACK_TARGET_FPS={rate}")
    for key, pattern in patterns.items():
        if key in env:
            if not re.fullmatch(pattern, env[key]):
                raise ValueError(f"invalid {key}")
            lines.append(f"export {key}={env[key]}")
    return "\n".join(lines)
