"""Reconstruct presentation intervals and their D3D12 work from a Black trace.

Event IDs establish ownership. Timestamps only validate and cut intervals after
a join, except for the exact keys carried by both sides of a wake or GPU sample.
No nearest-event matching is used to repair a truncated capture.
"""

from array import array
from bisect import bisect_left, bisect_right
from collections import Counter, OrderedDict, defaultdict, deque, namedtuple
from math import isfinite
from pathlib import Path
import re

MS = 1_000_000
TURN_WORDS = 14
LIMIT = 1 << 62  # Exclude pending, invalid and signed timestamp sentinels.
STAGES = ("before", "recording", "driver", "submit", "after", "gpu")
PARTS = ("until_close", "closed", "entry", "queue", "consumer", "opening", "unknown")

Event = namedtuple("Event", "t k tid call item a b c id")
EMPTY = Event(*([0] * 9))
Origin = namedtuple("Origin", "op item call created close first phase tries ready wake published restored creation_id")
Timing = namedtuple("Timing", "enter leave busy start idle deviation")
Present = namedtuple("Present", "submit display gpu thread")
Host = namedtuple("Host", "at api draws dispatches tid")
MISSING = Present(0, 0, 0, 0)
NO_HOST = Host(0, None, None, None, None)


class _Window(OrderedDict):
    """Bound outstanding references even if the capture stops consuming work."""

    def __setitem__(self, key, value):
        super().__setitem__(key, value)
        if len(self) > 8192:
            self.popitem(last=False)


class _Item:
    __slots__ = ("event", "call", "close", "created", "first", "tries", "linked",
                 "published", "restored", "creation_id")

    def __init__(self, event, call):
        self.event, self.call = event, call
        self.close = self.created = self.first = EMPTY
        self.published = self.restored = EMPTY
        self.creation_id = self.tries = 0
        self.linked = False


class _History:
    """Transient state between holes. Only snapshots at batch open survive."""

    def __init__(self, created):
        self.created = created
        self.calls, self.items, self.closes = (_Window() for _ in range(3))
        self.notice, self.heads, self.ready, self.woke = (_Window() for _ in range(4))
        self.pending = defaultdict(lambda: deque(maxlen=8192))
        self.active = defaultdict(list)
        self.turn_ends = {}

    def feed(self, e):
        k, u = e.k, e.tid
        if k == 1:
            self.calls[e.id] = e
        elif k == 3:
            self.items[e.id] = _Item(e, self.calls.get(e.call, EMPTY))
            if e.a in (1, 2, 3, 4):
                self.pending[u].append(e.id)
        elif k == 4:
            # Publication names the final token and the exact number of lists.
            tokens = self.pending.pop(u, ())
            if tokens and tokens[-1] == e.a and len(tokens) == e.b + 1:
                for token in tokens:
                    item = self.items.get(token)
                    if item and item.event.call == e.call and item.event.t <= e.t:
                        item.published = e
        elif k == 12:
            item = self.items.get(e.a)
            if item and item.event.t <= e.t:
                item.restored = e
        elif k == 29:
            self.created[e.id] = e
        elif k in (30, 31):
            self.closes[e.id] = (e, EMPTY, 0)
        elif k == 46:
            close, _, _ = self.closes.get(e.c, (EMPTY, EMPTY, 0))
            created = self.created.get(e.b, EMPTY)
            if close.id and close.a == e.a and e.b < close.id:
                if created.id and (created.a != close.a or created.t > close.t):
                    self.closes.pop(e.c)
                else:
                    self.closes[e.c] = close, created, e.b
        elif k == 33:
            self.closes.pop(e.b, None)
        elif k == 32:
            item = self.items.get(e.c)
            if item:
                close, created, creation_id = self.closes.get(e.b, (EMPTY, EMPTY, 0))
                if (not item.linked and close.a == e.a == item.event.b
                        and 0 < close.t <= item.event.t):
                    item.close, item.created, item.creation_id = close, created, creation_id
                else:
                    item.close = item.created = EMPTY
                    item.creation_id = 0
                item.linked = True
        elif k in (5, 45):
            self.notice[u] = k
        elif k == 28:
            self.heads[u] = e if self.notice.pop(u, None) == 5 else EMPTY
        elif k == 13:
            head = self.heads.pop(u, EMPTY)
            # A notifier can be a different thread from the producer.
            self.ready[e.a] = ((e, head) if e.a not in self.ready
                               and 0 < head.t <= e.a <= e.t else (EMPTY, EMPTY))
        elif k == 14:
            ready, head = self.ready.get(e.a, (EMPTY, EMPTY))
            self.woke[u] = ready, head, e
        elif k in (6, 7, 17):
            self.active[u].append(e)
            item = self.items.get(e.item)
            if item:
                if not item.tries and k == 6:
                    item.first = e
                item.tries += 1
        elif k == 8:
            stack = self.active.get(u)
            if stack:
                phase = stack.pop()
                pending = self.turn_ends.pop(phase.id, None)
                if phase.item != e.item:
                    stack.clear()
                elif pending:
                    turns, index = pending
                    turns[index] = e.t

    def snapshot(self, op):
        # Never inspect a token again after this point. It can resume on another
        # worker or open a second batch before this batch reaches submission.
        stack = self.active.get(op.tid)
        phase = stack[-1] if stack and stack[-1].item == op.item else EMPTY
        state = self.items.get(op.item)
        if not state:
            call = self.calls.get(op.call, EMPTY) if not op.item else EMPTY
            return Origin(op, EMPTY, call, EMPTY, EMPTY, EMPTY, phase, 0, EMPTY, EMPTY, EMPTY, EMPTY, 0)
        ready, head, wake = self.woke.get(op.tid, (EMPTY,) * 3)
        if not (op.item in (head.a, head.b, head.c)
                and state.event.t <= ready.a <= wake.b <= wake.t <= phase.t):
            ready = wake = EMPTY
        return Origin(op, state.event, state.call, state.created, state.close,
                      state.first, phase, state.tries, ready, wake,
                      state.published, state.restored, state.creation_id)


class _Trace:
    def __init__(self):
        self.open, self.attempt, self.submit = {}, {}, {}
        self.present, self.host, self.driver, self.gpu = {}, {}, {}, {}
        self.warnings = Counter()
        self.holes = []
        self.host_epoch, self.display_epoch = {}, {}
        self.turns = defaultdict(lambda: array("Q"))

    def add(self, table, key, value):
        if key in table:
            self.warnings["Identificadores repetidos sin atribución"] += 1
            table[key] = None
        else:
            table[key] = value

    def read(self, rows):
        # Creation is an immutable sequence ID, never a lookup by handle.
        # A cut invalidates mutable state, including every previous close.
        created = _Window()
        history = _History(created)
        last = 0
        for t, tag, call, item, a, b, c, seq in rows:
            k = tag & 65535
            if not k or (last and seq != last + 1) or not seq or not 0 < t < LIMIT:
                self.holes.append(last)
                if seq <= last and k:
                    created.clear()
                history = _History(created)
                self.warnings["Cortes en la secuencia de eventos"] += 1
                if not k:
                    last = max(last, b)
                    continue
                if seq <= last or not 0 < t < LIMIT:
                    continue
            last = seq
            if k == 50:
                self.display_epoch[call] = len(self.holes)
                self.add(self.present, call, Present(item, a, b, c))
            elif k == 53:
                self.host_epoch[call] = len(self.holes)
                self.add(self.host, call, Host(item, a, b, c, tag >> 16))
            elif k in (51, 52):
                table = self.driver if k == 51 else self.gpu
                self.add(table, (call, item), (a, b, c))
            elif k in (1, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 14, 17, 19, 28, 29,
                       30, 31, 32, 33, 45, 46, 47):
                e = Event(t, k, tag >> 16, call, item, a, b, c, seq)
                if k == 10:
                    self.add(self.open, a, history.snapshot(e))
                elif k == 11:
                    self.add(self.submit, a, e)
                elif k == 47:
                    self.turn(history, e)
                elif k == 19:
                    self.add(self.attempt, a, e)
                else:
                    history.feed(e)

    def turn(self, history, e):
        # An open batch can take many additional items. Keep compact records,
        # not an origin graph per turn. Expand only for reported stutters.
        origin = self.open.get(e.a)
        if not origin or (origin.op.b, origin.op.c) != (e.b, e.c):
            return
        row = history.snapshot(e)
        phase, item, call = row.phase, row.item, row.call
        if not 0 < phase.t <= e.t or phase.t < e.c or phase.id in history.turn_ends:
            return
        turns = self.turns[e.a]
        history.turn_ends[phase.id] = turns, len(turns) + 1
        turns.extend((phase.t, 0, e.id, e.tid, e.item, item.a, phase.k,
                      item.b if item.a in (1, 5) else 0, row.close.id,
                      call.id, call.a >> 32, call.b, item.tid, row.creation_id))

    def read_log(self, log):
        # Older diagnostics have the same identity keys. A gpu_batch "frame"
        # counts samples independently and must never be used as a frame ID.
        present, driver, gpu = {}, {}, {}
        with Path(log).open("rb") as lines:
            for line in lines:
                if b"compat latency12 frame=" not in line and b"compat gpu_batch frame=" not in line:
                    continue
                try:
                    d = {k: int(v) for k, v in re.findall(rb"(\w+)=(-?\d+)", line)}
                    if b"compat latency12 frame=" in line:
                        self.add(present, d[b"frame"], Present(d[b"submit_ns"], d[b"display_ns"],
                                                            d.get(b"gpu_ns", 0), d.get(b"thread_ns", 0)))
                    else:
                        key = (d[b"begin_ns"], d[b"queued_ns"])
                        start = key[1] + d[b"lead_ns"] if d[b"calibrated"] == 1 else 0
                        self.add(driver, key, (d[b"enter_ns"], d[b"leave_ns"], d[b"busy_ns"]))
                        self.add(gpu, key, (start, d[b"idle_ns"], d[b"deviation_ns"]))
                except (KeyError, ValueError):
                    self.warnings["Líneas de diagnóstico incompletas"] += 1
        for dest, extra in ((self.present, present), (self.driver, driver), (self.gpu, gpu)):
            for key, value in extra.items():
                dest.setdefault(key, value)

    def intervals(self):
        for f in sorted(self.present.keys() | self.host.keys()):
            if f <= 0:
                continue
            p, q = (self.present.get(i) or MISSING for i in (f - 1, f))
            h, j = (self.host.get(i) or NO_HOST for i in (f - 1, f))
            if 0 < p.display < q.display < LIMIT:
                yield f, p.display, q.display, "display", q, j
            elif 0 < h.at < j.at < LIMIT and h.api == j.api:
                yield f, h.at, j.at, "host", q, j
            elif 0 < p.submit < q.submit < LIMIT:
                yield f, p.submit, q.submit, "host", q, j

    def groups(self):
        groups = defaultdict(list)
        keys = Counter()
        broken = set()
        for bid, origin in self.open.items():
            sub = self.submit.get(bid)
            if not origin or not sub:
                if origin:
                    broken.add(origin.op.b)
                continue
            op = origin.op
            if not (op.b == sub.b and op.id < sub.id and (op.c or op.t) <= op.t
                    and (op.c or op.t) <= (sub.c or sub.t) <= sub.t):
                broken.update((op.b, sub.b))
                continue
            key = (op.c, sub.c)
            keys[key] += 1
            groups[sub.b].append((key, origin, sub))
        for bid, sub in self.submit.items():
            if sub and not self.open.get(bid):
                broken.add(sub.b)
        if self.holes:
            for epochs in (self.host_epoch, self.display_epoch):
                broken.update(f for f, epoch in epochs.items() if epochs.get(f - 1, epoch) != epoch)
        if broken:
            self.warnings["Cuadros con cortes o lotes incoherentes"] += len(broken)
        return groups, keys, broken


def _cut(start, end, cuts, totals):
    """Intersect ordered boundaries with [start,end), assigning each ns once."""
    for key, stop in cuts:
        if start >= end:
            break
        if stop > start:
            totals[key] += min(stop, end) - start
            start = min(stop, end)


def _before(lot, start, end):
    # Close may happen inside Execute. In that case it is not its predecessor.
    cuts = []
    entry, close = lot["call_ns"], lot["close_ns"]
    if close and entry and close <= entry:
        cuts.extend((("until_close", close), ("closed", entry)))
    elif entry:
        cuts.append(("unknown", entry))
    if lot["enqueue_ns"]:
        cuts.append(("entry" if entry else "unknown", lot["enqueue_ns"]))
        if lot["first_ns"]:
            cuts.append(("queue", lot["first_ns"]))
    if lot["attempt_ns"]:
        cuts.extend((("consumer" if lot["first_ns"] else "unknown", lot["attempt_ns"]),
                     ("opening", end)))
    else:
        cuts.append(("unknown", end))
    parts = dict.fromkeys(PARTS, 0)
    _cut(start, end, cuts, parts)
    return parts


def _turns(data, queued):
    # Flush scopes can nest. These spans are evidence, not additive stages.
    for i in range(0, len(data), TURN_WORDS):
        (start, stop, seq, tid, token, kind, phase, handle, close,
         call, guest, site, producer, creation) = data[i:i + TURN_WORDS]
        if start > queued:
            continue
        end = min(stop, queued) if stop >= start else None
        yield dict(id=seq, start_ns=start, end_ns=end, ms=(end - start) / MS if end else None,
                   tid=tid, token=token or None, kind=kind or None, phase=phase,
                   list_id=hex(handle) if handle else None, creation_id=creation or None, close_id=close or None,
                   call_id=call or None, guest_tid=guest or None,
                   site=hex(site) if site else None, producer_tid=producer or None)


def _lot(trace, origin, sub):
    (op, item, call, created, close, first, phase, tries, ready, wake,
     published, restored, creation_id) = origin
    att = trace.attempt.get(op.a)
    opened = op.c or op.t
    attempt = att.c if (att and att.item == op.item and att.tid == op.tid
                        and att.b == op.b and att.id > op.id and 0 < att.c <= opened) else None
    if not 0 < phase.t <= (attempt or opened):
        phase = ready = wake = EMPTY
    if not 0 < item.t <= (phase.t or attempt or opened):
        item = first = close = created = ready = wake = published = restored = EMPTY
        creation_id = 0
        if op.item:
            call = EMPTY
    if not 0 < call.t <= (item.t or attempt or opened):
        call = EMPTY
    if not item.id or not item.t <= first.t <= phase.t:
        first = EMPTY
    if published.t > first.t:
        published = EMPTY
    if restored.t > phase.t:
        restored = EMPTY
    is_list = item.a in (1, 5)
    linked = bool(attempt and call.id and item.id and first.id and phase.id
                  and (not is_list or close.id))
    complete = linked and (not is_list or created.id)
    return dict(id=op.a, token=op.item or None, kind=item.a or None,
                list_id=hex(item.b) if is_list else None, guest_tid=call.a >> 32 or None,
                site=hex(call.b) if call.b else None, queue=hex(call.c) if call.c else None,
                call_id=call.id or None, caller_tid=call.tid or None, call_ns=call.t or None,
                creation_id=creation_id or None, creation_ns=created.t or None,
                published_ns=published.t or None, restored_ns=restored.t or None,
                restore_tid=restored.tid or None, linked=linked, submit_token=sub.item or None,
                creation_tid=created.tid or None, close_id=close.id or None,
                close_ns=close.t or None, close_tid=close.tid or None, close_guest=close.b or None,
                producer_tid=item.tid or None, enqueue_ns=item.t or None,
                first_ns=first.t or None, first_tid=first.tid or None, turn_ns=phase.t or None,
                waker_tid=ready.tid or None, ready_ns=ready.a or None, wake_ns=wake.b or None,
                attempts=tries, attempt_ns=attempt, begin_ns=op.c or None, queued_ns=sub.c or None,
                open_event_ns=op.t, submit_event_ns=sub.t,
                consumer_tid=op.tid, submit_tid=sub.tid,
                coverage="complete" if complete else "partial")


def _timing(trace, key, count):
    driver, gpu = trace.driver.get(key), trace.gpu.get(key)
    if count == 1 and all(key) and driver and gpu:
        t = Timing(*driver, *gpu)
        if (key[1] <= t.enter <= t.leave < LIMIT and key[1] <= t.start < LIMIT
                and 0 < t.busy < LIMIT - t.start and 0 <= t.idle <= t.start
                and 0 <= t.deviation < LIMIT):
            return t
    return None


def _ms(counters):
    return {k: n / MS for k, n in counters.items()}


def _measure(trace, group, counts, lo, hi, broken, slow):
    totals, parts = dict.fromkeys(STAGES, 0), dict.fromkeys(PARTS, 0)
    lots = []
    cursor = lo
    error = 0
    for key, origin, sub in sorted(group, key=lambda row: row[0][1] or row[2].t):
        lot = _lot(trace, origin, sub)
        turns = trace.turns.pop(sub.a, ())
        lot["turn_count"] = len(turns) // TURN_WORDS
        if slow:
            lot["turns"] = list(_turns(turns, sub.c or sub.t))
            lot["turn_count"] = len(lot["turns"])
        elif turns:
            # Keep all list links even on a fast control. Large captures can
            # have millions of turns, so omit repeated field names here.
            lot["turn_rows"] = list(turns)
        lots.append(lot)
        stages = dict.fromkeys(STAGES, 0)
        before = dict.fromkeys(PARTS, 0)
        t = _timing(trace, key, counts[key])
        if t:
            begin, queued = key
            idle = t.start - t.idle
            # Adjacent calibrated samples can disagree by a clock tick. Large
            # overlaps reduce coverage even though we still count their union.
            if cursor > lo and cursor - idle > error + t.deviation:
                broken = True
            start = max(cursor, idle)
            end = min(hi, t.start)
            _cut(start, end, zip(STAGES, (begin, queued, t.enter, t.leave, t.start)), stages)
            _cut(max(cursor, t.start), hi, (("gpu", t.start + t.busy),), stages)
            before = _before(lot, start, start + stages["before"])
            cursor, error = max(cursor, t.start + t.busy), t.deviation
            lot.update(enter_ns=t.enter, leave_ns=t.leave, gpu_start_ns=t.start,
                       gpu_end_ns=t.start + t.busy, deviation_ns=t.deviation, idle_start_ns=idle)
        else:
            lot["coverage"] = "partial"
            driver = trace.driver.get(key)
            if (all(key) and counts[key] == 1 and driver
                    and key[1] <= driver[0] <= driver[1] < LIMIT):
                # These CPU-side markers don't imply calibrated GPU intervals.
                lot.update(enter_ns=driver[0], leave_ns=driver[1])
            trace.warnings["Lotes sin pareja GPU calibrada válida"] += 1
        for stage, n in stages.items():
            totals[stage] += n
        for stage, n in before.items():
            parts[stage] += n
        lot.update(stages=_ms(stages), before_parts=_ms(before),
                   idle_ms=(sum(stages.values()) - stages["gpu"]) / MS)
    if group and trace.holes:
        low = min(origin.op.id for _, origin, _ in group)
        high = max(sub.id for _, _, sub in group)
        broken |= bisect_left(trace.holes, low) != bisect_left(trace.holes, high)
    coverage = "unknown"
    if broken or lots:
        coverage = ("complete" if not broken and all(lot["coverage"] == "complete" for lot in lots)
                    else "partial")
    lead = max(lots, key=lambda lot: (lot["idle_ms"], lot["stages"]["gpu"]), default=None)
    if lead and not (lead["idle_ms"] or lead["stages"]["gpu"]):
        lead = None
    linked = bool(lots and not broken and all(lot["linked"] and "gpu_start_ns" in lot for lot in lots))
    host_route = bool(lots and not broken and all(lot["linked"] for lot in lots))
    return lots, lead, coverage, _ms(totals), _ms(parts), (hi - lo - sum(totals.values())) / MS, linked, host_route


def _chain(lot, host, present, source, end, frame):
    steps = []

    def add(name, when, tid, detail, identity=None):
        if when and 0 < when < LIMIT:
            step = dict(name=name, at_ns=when, tid=tid, detail=detail)
            if identity:
                step["id"] = identity
            steps.append(step)

    if lot:
        b = f'Lote {lot["id"]}'
        token = f'Token {lot["token"]}'
        label = f'Lista {lot["list_id"]}'
        add("Creación de lista", lot["creation_ns"], lot["creation_tid"], label, lot["creation_id"])
        add("Cierre de lista", lot["close_ns"], lot["close_tid"], label, lot["close_id"])
        site = lot["site"] or "dirección desconocida"
        guest = lot["guest_tid"] or "desconocido"
        add("Entrada a la API", lot["call_ns"], lot["caller_tid"],
            f"Hilo invitado {guest} · {site}", lot["call_id"])
        add("Encolado", lot["enqueue_ns"], lot["producer_tid"], token, lot["token"])
        add("Publicación", lot["published_ns"], lot["producer_tid"], token)
        add("Reinserción", lot["restored_ns"], lot["restore_tid"], token)
        add("Notificación", lot["ready_ns"], lot["waker_tid"], token)
        tid = lot["consumer_tid"]
        add("Despertar", lot["wake_ns"], tid, token)
        add("Primer consumo", lot["first_ns"], lot["first_tid"], token)
        if lot["attempts"] > 1:
            add("Reanudación", lot["turn_ns"], tid, f'{token} · turno {lot["attempts"]}')
        add("Intento de apertura", lot["attempt_ns"], tid, b)
        add("Apertura" if lot["begin_ns"] else "Marca de apertura",
            lot["begin_ns"] or lot["open_event_ns"], tid, b, lot["id"])
        add("Envío al controlador" if lot["queued_ns"] else "Marca de envío",
            lot["queued_ns"] or lot["submit_event_ns"], lot["submit_tid"], b)
        add("Entrada a Vulkan", lot.get("enter_ns"), None, b)
        add("Retorno de Vulkan", lot.get("leave_ns"), None, b)
        add("Inicio de GPU", lot.get("gpu_start_ns"), None, b)
        add("Fin de GPU", lot.get("gpu_end_ns"), None, b)
    detail = f"Cuadro {frame}"
    if source == "host" and end != host.at:
        add("Envío de Present", end, None, detail)
    else:
        add("Present de la aplicación", host.at, host.tid, detail)
        if source == "display":
            if present.submit != host.at:
                add("Envío de Present", present.submit, None, detail)
            add("Presentación en pantalla", end, None, detail)
    return sorted(steps, key=lambda step: step["at_ns"])


def _explain(lead, coverage):
    if coverage == "unknown":
        return "Sin lotes enlazados al cuadro."
    if not lead:
        return "Ningún lote con tiempo calibrado dentro del intervalo."
    if not lead["idle_ms"]:
        return "Solo se observa trabajo de GPU en los lotes enlazados a este intervalo."
    names = dict(before="antes de abrir", recording="durante la grabación",
                 driver="en la cola del controlador", submit="en el envío a Vulkan",
                 after="tras el envío")
    phase = max(names, key=lead["stages"].get)
    return (f'Mayor hueco de GPU observado en el lote {lead["id"]} '
            f'({lead["idle_ms"]:.2f} ms, principalmente {names[phase]}). '
            "El intervalo por sí solo no demuestra la causa.")


def _compare(frames, signatures):
    """Compare a slow batch to its ordinal peer, not the normal frame's peak."""
    def usable(f):
        return ((f["linked"] and f["lead_batch"] is not None)
                or (f["source"] == "host" and f["host_route"])
                or f["api"] == 11 or (f["coverage"] == "unknown" and f["api"] in (11, 12)))

    normal = sorted((f for f in frames if not f["slow"] and usable(f)),
                    key=lambda f: f["start_ns"])
    starts = [f["start_ns"] for f in normal]
    radius = 1000 * MS
    for f in frames:
        if not f["slow"]:
            continue
        if not usable(f):
            f["reason"] += " Sin referencia fiable por falta de cobertura."
            continue
        if not (f["draws"] or f["dispatches"]):
            f["reason"] += " Sin recuentos de trabajo suficientes para comparar."
            continue
        match_route = f["host_route"]
        if match_route:
            i = next(i for i, lot in enumerate(f["lots"]) if lot["id"] == f["chain_batch"])
            signature = signatures[f["id"]][i]
        t = f["start_ns"]
        best = None
        for j in range(bisect_left(starts, t - radius), bisect_right(starts, t + radius)):
            g = normal[j]
            if (g["source"] != f["source"] or g["api"] != f["api"] or g["batches"] != f["batches"]
                    or (match_route and (not g["host_route"] or signatures[g["id"]][i] != signature))
                    or (f["linked"] and not g["linked"])):
                continue
            load = [abs(g[k] - f[k]) / max(f[k], 1) for k in ("draws", "dispatches")]
            if max(load) <= .15:
                # Each dimension is normalized to the width of its search band.
                dt = abs(t - g["start_ns"])
                score = sum(load) / .15 + dt / radius
                best = min(best or (float("inf"), 0), (score, g["id"]))
        scope = ("igual número de lotes y ruta del lote" if match_route else
                 "solo carga de la aplicación, sin cadena gráfica")
        if best:
            f["control"] = best[1]
            f["reason"] += (f" Referencia #{best[1]} en ±1 s con igual API y origen, "
                            f"{scope}, dibujos y despachos dentro del 15 %. "
                            "La cercanía solo aproxima la escena.")
        else:
            f["reason"] += (f" Sin cuadro normal en ±1 s con igual API y origen, {scope} "
                            "y con dibujos y despachos dentro del 15 %.")


def analyze(rows, log: Path = None, threshold_ms=45.0):
    """Consume ordered 8Q events once. Expand nested turns for slow frames."""
    if not isfinite(threshold_ms) or threshold_ms <= 0:
        raise ValueError("El umbral de tirones debe ser positivo y finito.")
    trace = _Trace()
    trace.read(rows)
    if log:
        trace.read_log(log)
    groups, keys, broken = trace.groups()
    frames, signatures = [], {}
    for f, lo, hi, source, present, host in trace.intervals():
        group = groups.get(f, ())
        ms = (hi - lo) / MS
        slow = ms > threshold_ms
        lots, lead, coverage, stages, parts, unknown, linked, host_route = _measure(
            trace, group, keys, lo, hi, f in broken, slow)
        # Early v2 streams classified SPIR-V draws as D3D11. Only an exact
        # D3D12 command-list lineage for this frame can override that tag.
        if (host.api == 11 and coverage == "complete" and host_route and
                any(l["kind"] in (1, 5) and l["close_id"] and l["creation_id"] for l in lots)):
            host = host._replace(api=12)
            trace.warnings["Etiqueta D3D11 corregida por listas D3D12 enlazadas"] += 1
        reason = _explain(lead, coverage)
        route = lead
        if not lead and lots:
            route = next((lot for lot in reversed(lots) if lot["linked"]), lots[-1])
            reason += f' Se muestra el lote {route["id"]} sin atribuirle la demora.'
        if source == "host":
            reason += " Intervalo de la aplicación sin confirmación de pantalla."
        if coverage == "partial":
            reason += (" Se conserva la ruta desde el cierre, falta la creación de alguna lista."
                       if linked else " Cadena incompleta.")
        signatures[f] = [(lot["kind"], lot["site"], lot["queue"]) for lot in lots]
        frames.append(dict(
            id=f, start_ns=lo, end_ns=hi, ms=ms, slow=slow, source=source,
            draws=host.draws, dispatches=host.dispatches, api=host.api, batches=len(lots),
            host_ns=host.at or None, host_tid=host.tid, display_ns=hi if source == "display" else None,
            submit_ns=present.submit or None, gpu_ns=present.gpu or None, thread_ns=present.thread,
            coverage=coverage, linked=linked, host_route=host_route, stages=stages, before_parts=parts, unknown_ms=unknown,
            lead_batch=lead["id"] if lead else None, chain_batch=route["id"] if route else None,
            lots=lots, chain=_chain(route, host, present, source, hi, f), control=None, reason=reason))
    _compare(frames, signatures)
    warnings = [f"{message} ({n})" for message, n in trace.warnings.items()]
    if not frames:
        warnings.append("No hay dos presentaciones consecutivas válidas.")
    if any(f["source"] == "host" for f in frames):
        warnings.append("Los intervalos de la aplicación no confirman el ritmo en pantalla.")
    return dict(frames=frames, warnings=warnings, threshold_ms=threshold_ms)
