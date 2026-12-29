"""Stream a Black flight recording into a portable, offline profiler session."""

import bisect
import heapq
import json
import struct
from collections import OrderedDict, defaultdict
from pathlib import Path

from black_frames import analyze

TEMPLATE = None  # Supplied by the embedded host, otherwise loaded next to this module.
ROW = struct.Struct("<8Q")
MAGIC = int.from_bytes(b"BLKTRC2\0", "little")
MS = 1_000_000
SPAN_NAMES = {
    60: "Parada de hilos", 61: "Espera de World", 62: "Paso de la VM",
    63: "Ejecución traducida", 64: "Trabajo del sistema", 65: "Hilo aparcado",
    66: "Traducción JIT", 67: "Win32", 68: "Hilo suspendido", 69: "Sin hilos ejecutables",
}


class Recording:
    """A bounded reader. Keep complete rows even if the process died mid-write."""

    def __init__(self, path):
        self.path = Path(path)
        self.warnings = []
        with self.path.open("rb") as f:
            head = f.read(ROW.size)
            if len(head) != ROW.size:
                raise ValueError("Cabecera incompleta de black.trace")
            magic, version, capacity, limit, start, flight, before, after = ROW.unpack(head)
            if magic != MAGIC or version != 2 or not limit or flight > 1:
                raise ValueError("Formato de black.trace desconocido")
            size = f.seek(0, 2)
            blocks, extra = divmod(size, ROW.size)
            f.seek((blocks - 1) * ROW.size)
            end, kind, total, saved, lost, windows, clipped, seq = ROW.unpack(f.read(ROW.size))
        footer = blocks > 1 and kind == 65535 and seq == 0
        self.count = blocks - 1 - int(footer)
        self.limit = limit / MS
        complete = footer and not extra
        if not footer:
            self.warnings.append("La sesión terminó sin cierre. Se muestran los registros enteros recuperados.")
            total = saved = self.count
            lost = windows = clipped = None
        if extra:
            self.warnings.append("Se descartó un registro incompleto al final.")
        if saved != self.count or total < saved or (not flight and total != saved):
            self.warnings.append("El recuento de eventos difiere del cierre.")
            complete = False
        if lost:
            self.warnings.append(f"La cola se llenó. {lost} eventos perdidos sin posición exacta.")
        if clipped:
            self.warnings.append(f"La historia circular alcanzó su límite de memoria en {clipped} eventos.")
        if flight:
            self.warnings.append("Modo circular. El detalle entre ventanas se descarta deliberadamente.")
        self.capture = dict(events=self.count, total=total, dropped=lost, complete=bool(complete and not lost and not clipped),
                            windows=windows, start_ns=start, end_ns=end if footer else None, flight=bool(flight),
                            capacity=capacity, before_ms=before / MS, after_ms=after / MS, clipped=clipped)

    def rows(self):
        with self.path.open("rb") as f:
            f.seek(ROW.size)
            left = self.count
            while left:
                count = min(left, 8192)
                data = f.read(count * ROW.size)
                if len(data) != count * ROW.size:
                    raise ValueError("La captura cambió durante el análisis")
                yield from ROW.iter_unpack(data)
                left -= count

    def checked(self):
        last = 0
        damaged = False
        for row in self.rows():
            seq = row[7]
            if seq <= last or not row[0] or (row[1] & 65535) in (0, 65535):
                damaged = True
                yield (row[0], 0, 0, 0, last + 1, last, 0, 0)
                continue
            if seq != last + 1:
                damaged |= not self.capture["flight"]
                yield (row[0], 0, 0, 0, last + 1, seq - 1, 0, 0)
            last = seq
            yield row
        if damaged:
            self.warnings.append("Hay identificadores ausentes o desordenados en la captura.")
            self.capture["complete"] = False


def sample_detail(model, sid, guest):
    if model is not None:
        sample = model.perf["stacks"].get(sid)
        if sample:
            _, _, kind, addr, pc, _, _ = sample
            if not kind:
                module, name, _ = model.frame(pc)
                return f"{module} · {name}"
            site, name = model.perf["guest"].get(addr, (hex(addr), "?"))
            return f"JIT {kind} · {site if name == '?' else name}"
    return f"Pila {sid}" + (f" · {guest:#x}" if guest else "")


def closing_window(frame):
    """Part of this displayed interval spent waiting for the lead list to close."""
    if frame.get("coverage") != "complete" or not frame.get("lead_batch"):
        return None
    for lot in frame["lots"]:
        if lot["id"] == frame["lead_batch"]:
            duration = round(lot["before_parts"]["until_close"] * MS)
            if duration and lot["close_tid"] and lot["close_ns"]:
                end = min(frame["end_ns"], lot["close_ns"])
                return lot["close_tid"], max(frame["start_ns"], end - duration), end
    return None


def poll_bounds(duration, overlap, waited):
    # A translation records the sum of its WFE intervals. If a frame or
    # closure cuts it, we cannot assume a uniform distribution of waits.
    return max(0, waited - (duration - overlap)), min(waited, overlap)


def poll_text(bounds):
    lo, hi = bounds
    return f"{lo / MS:.3f} ms" if lo == hi else f"{lo / MS:.3f}–{hi / MS:.3f} ms"


class Brief:
    """Join only complete per-worker buckets. Never interpolate across frame edges."""
    def __init__(self):
        self.pending = OrderedDict()

    def accept(self, kind, tid, start, end, words):
        key = tid, start, end
        if kind == 301:
            if 0 < start <= end:
                self.pending[key] = (words[0], unpack_pairs(words[1:]), None)
                if len(self.pending) > 256:
                    self.pending.popitem(last=False)
            return
        row = self.pending.pop(key, None)
        if not row:
            return
        guest, ns, counts = row
        if kind == 302:
            if counts is not None:
                return
            counts = [(word >> shift) & 65535 for word in words for shift in (0, 16, 32, 48)]
            if ns[1]:
                self.pending[key] = guest, ns, counts
                return
            parts = [0] * 8
        else:
            parts = unpack_pairs(words)
        if counts is None or sum(ns) > end - start or sum(parts) != ns[1]:
            return
        poll = (counts[7] << 16) | counts[6]
        if poll > ns[2]:
            return
        return (tid, guest), ns + parts + [poll], counts[:6] + counts[8:15]


def unpack_pairs(words):
    return [v for word in words for v in (word & 0xffffffff, word >> 32)]


def activity(recording, frames, model):
    # Use a second streaming pass. Keep only the longest intersecting spans
    # and a bounded sample of CPU stacks per interval, including its control.
    ordered = sorted(frames, key=lambda f: f["start_ns"])
    starts = [f["start_ns"] for f in ordered]
    ends, latest = [], 0
    for f in ordered:
        latest = max(latest, f["end_ns"])
        ends.append(latest)
    selected = {f["control"] for f in ordered if f["slow"]}
    closing = [closing_window(f) if f["slow"] or f["id"] in selected else None
               for f in ordered]
    # Count before truncating the UI selection. A sleeping background thread
    # can span the entire frame without participating in the late submission.
    observed = defaultdict(lambda: defaultdict(int))
    polling = defaultdict(lambda: [0, 0])
    missing_poll = set()
    world_counts = defaultdict(int)
    # Compare waits in the same wall-clock interval without attributing a
    # different thread's polling or lock contention to the closing thread.
    concurrent = defaultdict(dict)
    totals = defaultdict(lambda: [0, 0, 0])
    choices = defaultdict(list)
    origin = int(model.perf["head"].get("mono_us", 0)) * 1000 if model else 0
    waits = OrderedDict()
    brief = Brief()
    short = defaultdict(dict)
    last = 0
    for t, tag, call, item, a, b, c, seq in recording.rows():
        if seq != last + 1:
            waits.clear()
            brief.pending.clear()
        last = seq
        kind = tag & 65535
        if kind in (301, 302, 304):
            bucket = brief.accept(kind, tag >> 16, call, t, (item, a, b, c))
            if bucket:
                worker, times, counts = bucket
                i = bisect.bisect_right(starts, call) - 1
                if i >= 0 and t <= ordered[i]["end_ns"]:
                    workers = short[i]
                    if worker in workers or len(workers) < 64:
                        ns, calls = workers.setdefault(worker, ([0] * len(times), [0] * len(counts)))
                        for j, value in enumerate(times):
                            ns[j] += value
                        for j, value in enumerate(counts):
                            calls[j] += value
            continue
        sample = kind == 70
        if sample:
            if not origin or model.freq <= 0:
                continue
            start = stop = origin + (a - model.t0) * 1_000_000_000 // model.freq
            tid, name = item, "Muestra de CPU"
        elif kind in (24, 35) and call:
            # Hold or an additional future QueueWait on an already held queue.
            waits[call] = (t, a, b, c, tag >> 16)
            if len(waits) > 8192:
                waits.popitem(last=False)
            continue
        elif kind in (34, 43) and a in waits:
            start, queue, fence, value, tid = waits.pop(a)
            if (kind == 34 and queue != b) or (kind == 43 and (fence, value) != (b, c)) or t < start:
                continue
            # This is a logical GPU queue wait, never a blocked CPU thread.
            stop, name, call, b, c = t, "Espera de cola D3D12", queue, fence, value
        elif kind in SPAN_NAMES and 0 < a <= t:
            start, stop, tid, name = a, t, tag >> 16, SPAN_NAMES[kind]
            if kind in (65, 67, 69):
                api = struct.pack("<3Q", call, item, c).split(b"\0")[0].decode("utf8", "replace")
                if api:
                    name = api if kind == 67 else f"{name} · {api}"
        else:
            continue
        measured = kind == 63 and c == 1 and call <= stop - start and (not call or item != 0)
        if not sample:
            stat = totals[name]
            stat[0] += 1
            stat[1] += stop - start
            stat[2] = max(stat[2], stop - start)
        for i in range(bisect.bisect_right(ends, start), bisect.bisect_left(starts, max(stop, start + 1))):
            f = ordered[i]
            at = max(start, f["start_ns"])
            length = min(stop, f["end_ns"]) - at
            if length < 0 or (not length and not sample):
                continue
            heap = choices[i, sample]
            limit = (16 if sample else 48) if f["slow"] or f["id"] in selected else 4
            window = closing[i]
            relevant = False
            if window and tid != window[0] and kind in (61, 63) and b:
                overlap = min(stop, window[2]) - max(start, window[1])
                peers = concurrent[i]
                if overlap > 0 and ((tid, b) in peers or len(peers) < 64):
                    peer = peers.setdefault((tid, b), dict(world=0, lo=0, hi=0, valid=True))
                    if kind == 61:
                        peer["world"] += overlap
                    elif measured:
                        lo, hi = poll_bounds(stop - start, overlap, call)
                        peer["lo"] += lo
                        peer["hi"] += hi
                    else:
                        peer["valid"] = False
            if window and tid == window[0] and kind not in (34, 43):
                overlap = min(stop, window[2]) - max(start, window[1])
                relevant = window[1] <= start < window[2] if sample else overlap > 0
                if relevant and not sample:
                    observed[i][name] += overlap
                    if kind == 61:
                        world_counts[i] += 1
                    if measured:
                        lo, hi = poll_bounds(stop - start, overlap, call)
                        polling[i][0] += lo
                        polling[i][1] += hi
                    elif kind == 63:
                        # A legacy or inconsistent span cannot be counted as zero.
                        missing_poll.add(i)
            poll = poll_bounds(stop - start, length, call) if measured and call else None
            entry = (kind == 69, relevant, length, seq, name, tid, at, kind, call, b, c, poll)
            if len(heap) < limit:
                heapq.heappush(heap, entry)
            elif entry > heap[0]:
                heapq.heapreplace(heap, entry)
    for i in missing_poll:
        polling.pop(i, None)
    for i, f in enumerate(ordered):
        if i in short:
            f["brief"] = [
                dict(tid=tid, guest=guest, phases_ns=ns[:6], step_ns=ns[6:14],
                     polling_ns=ns[14], phases_count=counts[:6], step_count=counts[6:])
                for (tid, guest), (ns, counts) in sorted(short[i].items())
            ]
        spans = []
        for _, relevant, length, seq, name, tid, at, kind, call, b, c, poll in choices[i, False] + choices[i, True]:
            if kind == 70:
                detail = sample_detail(model, call, c)
            elif kind in (34, 43):
                detail = f"Cola {call:#x} · fence {b:#x} · valor {c}"
            elif kind == 66:
                detail = f"IP {b:#x}"
            else:
                detail = f"Hilo invitado {b}" if b else ""
            if poll:
                detail = " · ".join(filter(None, (detail, f"PeekMessage · WFE {poll_text(poll)}")))
            if relevant:
                detail = " · ".join(filter(None, ("Hilo de cierre", detail)))
            spans.append(dict(name=name, tid=tid, at_ns=at, ms=length / MS, detail=detail, id=seq))
        f["spans"] = sorted(spans, key=lambda s: s["at_ns"])
        if i in observed:
            tid, begin, end = closing[i]
            top = sorted(observed[i].items(), key=lambda item: -item[1])[:3]
            f["close_activity"] = dict(tid=tid, start_ns=begin, end_ns=end,
                                       spans_ms={k: v / MS for k, v in top})
            if i in polling:
                lo, hi = polling[i]
                f["close_activity"]["polling_ms"] = dict(lower=lo / MS, upper=hi / MS)
            if world_counts[i]:
                f["close_activity"]["world_waits"] = world_counts[i]
            other = max(((peer["lo"], peer["hi"], host, guest, peer["world"])
                         for (host, guest), peer in concurrent.get(i, {}).items()
                         if peer["valid"] and peer["hi"]), default=None)
            if other:
                lo, hi, host, guest, world = other
                f["close_activity"]["concurrent_poll"] = dict(
                    tid=host, guest=guest, lower=lo / MS, upper=hi / MS, world_ms=world / MS)
            if f["slow"]:
                labels = [(f"{world_counts[i]} esperas de World" if k == SPAN_NAMES[61] and
                           world_counts[i] > 1 else k, v) for k, v in top]
                detail = ", ".join(f"{k} {v / MS:.2f} ms" for k, v in labels)
                f["reason"] += (f" Durante {(end-begin) / MS:.2f} ms antes del cierre, "
                                f"el hilo {tid} registró {detail}. Son intervalos de reloj "
                                "que pueden solaparse e incluir tiempo sin CPU.")
                if i in polling and polling[i][1]:
                    f["reason"] += (f" Los tramos de ejecución traducida registrados incluyen {poll_text(polling[i])} "
                                    "en pausas WFE de PeekMessage.")
                if other:
                    extra = f" y {world / MS:.2f} ms esperando a World" if world else ""
                    f["reason"] += (f" En paralelo, el hilo invitado {guest} registró "
                                    f"{poll_text((lo, hi))} en pausas WFE de PeekMessage{extra}.")
        if f["slow"]:
            idle = sum(s["ms"] for s in spans if s["name"].startswith("Sin hilos ejecutables"))
            if idle >= f["ms"] / 2:
                longest = max((s for s in spans if s["name"].startswith("Sin hilos ejecutables")),
                              key=lambda s: s["ms"])
                f["reason"] = f'{longest["name"]} ({idle:.2f} ms de inactividad observada). ' + f["reason"]
    return [dict(name=k, count=n, ms=t / MS, max_ms=m / MS) for k, (n, t, m) in sorted(totals.items())]


def session(run, summary=None, model=None, log=None):
    run = Path(run)
    folded = run / "stacks.folded"
    stacks = []
    if folded.is_file():
        with folded.open(errors="replace") as stream:
            for line in stream:
                stack, _, count = line.strip().rpartition(" ")
                if stack and count.isdigit():
                    stacks.append([stack, int(count)])
                if len(stacks) == 10_000:
                    break
    data = dict(schema="black-prof/2", summary=summary, stacks=stacks, label=run.name,
                frames=[], warnings=[], activity=[], capture=None)
    if not (run / "black.trace").is_file():
        # The Android log is transferred separately. If exporting the binary
        # stream failed, exact presentation stamps still tell us what the
        # user saw. Never manufacture a batch, control or CPU span from them.
        if log and Path(log).is_file():
            recovered = analyze((), log=log)
            if recovered["frames"]:
                data.update(recovered)
                data["warnings"].append(
                    "Falta black.trace. Se recuperaron los intervalos del registro de presentación. "
                    "No hay trazabilidad de listas ni muestras de CPU por cuadro.")
                return data
        if summary is None:
            raise ValueError("Falta black.trace o black.perf")
        data["warnings"].append("Sesión de CPU sin registro de eventos.")
        return data
    trace = Recording(run / "black.trace")
    data.update(analyze(trace.checked(), log=log, threshold_ms=trace.limit))
    data["capture"] = trace.capture
    data["warnings"].extend(trace.warnings)
    if trace.capture["dropped"]:
        # Drops have no sequence number. Never promote a possibly incomplete
        # causal path to confirmed evidence or a strict matched experiment.
        for frame in data["frames"]:
            if frame["coverage"] == "complete":
                frame["coverage"] = "partial"
            frame["control"] = None
            frame["reason"] = "Hay pérdidas sin localizar. La cadena es orientativa."
    data["activity"] = activity(trace, data["frames"], model)
    return data


def render(run, data):
    run = Path(run)
    template = TEMPLATE or Path(__file__).with_name("profiler.html").read_text(encoding="utf8")
    if template.count("__BLACK_DATA__") != 1:
        raise ValueError("Plantilla de Black Profiler inválida")
    payload = json.dumps(data, ensure_ascii=False, separators=(",", ":"), allow_nan=False)
    (run / "session.json").write_text(payload + "\n", encoding="utf8")
    safe = payload.replace("&", "\\u0026").replace("<", "\\u003c").replace(">", "\\u003e")
    path = run / "index.html"
    path.write_text(template.replace("__BLACK_DATA__", safe), encoding="utf8")
    return path
