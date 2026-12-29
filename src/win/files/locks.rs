use super::*;
use std::cell::Cell;
use std::rc::Rc;

const FAIL_IMMEDIATELY: u32 = 1;
const EXCLUSIVE: u32 = 2;
const MAX_LOCKS: usize = 4096;
pub(super) const CONFLICT: u64 = 0xc0000054;
pub(super) const DENIED: u64 = 0xc0000055;
pub(super) const NOT_LOCKED: u64 = 0xc000007e;

#[derive(Clone, Copy)]
struct Region {
    owner: u64,
    start: u64,
    last: u64,
    zero: bool,
    exclusive: bool,
}

impl Region {
    fn overlaps(self, other: Self) -> bool {
        self.start <= other.last && other.start <= self.last
    }

    fn blocker(self, active: &[Self]) -> Option<u64> {
        active
            .iter()
            .find(|r| {
                self.overlaps(**r) && (self.exclusive || (r.exclusive && self.owner != r.owner))
            })
            .map(|r| r.owner)
    }
}

struct Pending {
    region: Region,
    blocker: u64,
    ov: u64,
    event: u64,
    tid: u32,
    completion: Option<completion::Association>,
    result: Rc<Cell<Option<u32>>>,
}

impl Pending {
    fn finish(&self, image: &mut Image, sync: &mut sync::Sync, status: u64) -> bool {
        let valid = report(image, self.ov, status);
        let status = if !valid && status == 0 {
            STATUS_ACCESS_VIOLATION
        } else {
            status
        };
        if let Some(association) = &self.completion {
            sync.wake |= association.finish_lock(self.ov, status);
        }
        if self.event & !1 != 0 {
            sync.signal(self.event & !1, true);
        }
        self.result.set(Some(handles::io_error_code(status)));
        sync.wake |= Rc::strong_count(&self.result) > 1;
        status == 0
    }
}

#[derive(Default)]
struct Table {
    active: Vec<Region>,
    pending: Vec<Pending>,
}

impl Table {
    fn cancel(
        &mut self,
        image: &mut Image,
        sync: &mut sync::Sync,
        matches: impl Fn(&Pending) -> bool,
    ) -> usize {
        let before = self.pending.len();
        self.pending.retain(|p| {
            if !matches(p) {
                return true;
            }
            p.finish(image, sync, STATUS_CANCELLED);
            false
        });
        before - self.pending.len()
    }
}

#[derive(Default)]
pub(super) struct Locks {
    tables: BTreeMap<String, Table>,
    count: usize,
}

impl Data {
    pub(super) fn key<'a>(&self, path: &'a str) -> &'a str {
        if matches!(self, Self::Exe) {
            r"c:\game.exe"
        } else {
            path
        }
    }
}

fn report(image: &mut Image, ov: u64, status: u64) -> bool {
    ov == 0 || completion::progress(image, ov, status, 0).is_ok()
}

impl Locks {
    pub(super) fn active(&self, key: &str) -> bool {
        self.tables.contains_key(key)
    }

    pub(super) fn blocked(
        &self,
        path: &str,
        owner: u64,
        pos: usize,
        size: usize,
        write: bool,
    ) -> bool {
        if self.count == 0 || size == 0 {
            return false;
        }
        let Some(table) = self.tables.get(path) else {
            return false;
        };
        let last = pos.saturating_add(size - 1) as u64;
        table.active.iter().any(|r| {
            (pos as u64) <= r.last
                && r.start <= last
                && if r.exclusive { r.owner != owner } else { write }
        })
    }

    pub(super) fn read_limit(&self, key: &str, owner: u64, pos: usize) -> usize {
        if self.count == 0 {
            return usize::MAX;
        }
        self.tables
            .get(key)
            .and_then(|table| {
                table
                    .active
                    .iter()
                    .filter(|r| r.exclusive && r.owner != owner && r.last >= pos as u64)
                    .map(|r| r.start as usize)
                    .min()
            })
            .unwrap_or(usize::MAX)
    }

    pub(super) fn associate(
        &mut self,
        key: &str,
        owner: u64,
        association: &completion::Association,
    ) -> bool {
        let Some(table) = self.tables.get_mut(key) else {
            return true;
        };
        let eligible = |p: &Pending| p.region.owner == owner && p.event & 1 == 0;
        let count = table.pending.iter().filter(|p| eligible(p)).count();
        if !association.reserve_locks(count) {
            return false;
        }
        for p in table.pending.iter_mut().filter(|p| eligible(p)) {
            p.completion = Some(association.clone());
        }
        true
    }

    fn release(
        &mut self,
        key: &str,
        owner: u64,
        unlock: Option<Region>,
        image: &mut Image,
        sync: &mut sync::Sync,
    ) -> bool {
        let Some(table) = self.tables.get_mut(key) else {
            return false;
        };
        let before = table.active.len() + table.pending.len();
        if let Some(r) = unlock {
            // An exact shared lock over an exclusive lock is released second.
            let Some(i) = table.active.iter().position(|a| {
                a.owner == owner && a.start == r.start && a.last == r.last && a.zero == r.zero
            }) else {
                return false;
            };
            table.active.remove(i);
        } else {
            table.cancel(image, sync, |p| p.region.owner == owner);
            table.active.retain(|a| a.owner != owner);
        }
        table.pending.retain_mut(|p| {
            // One known conflict suffices until that handle closes or unlocks
            // an overlapping range. Earlier grants still take priority.
            if p.blocker != owner || unlock.is_some_and(|r| !p.region.overlaps(r)) {
                return true;
            }
            if let Some(blocker) = p.region.blocker(&table.active) {
                p.blocker = blocker;
                return true;
            }
            if p.finish(image, sync, 0) {
                table.active.push(p.region);
            }
            false
        });
        let left = table.active.len() + table.pending.len();
        self.count -= before - left;
        if left == 0 {
            self.tables.remove(key);
        }
        true
    }

    pub(super) fn close(
        &mut self,
        key: &str,
        owner: u64,
        image: &mut Image,
        sync: &mut sync::Sync,
    ) {
        if self.count != 0 {
            self.release(key, owner, None, image, sync);
        }
    }
}

fn pair(lo: u64, hi: u64) -> u64 {
    u64::from(lo as u32) | (hi << 32)
}

impl System {
    pub(super) fn cancel_file(
        &mut self,
        image: &mut Image,
        id: u64,
        ov: u64,
        current_thread: bool,
    ) -> Result<u64> {
        let reads = self.files.io.cancel(
            id,
            if current_thread { 0 } else { ov },
            current_thread.then_some(image.tid),
            image,
            &mut self.sync,
        );
        let local = &mut *self.files;
        let Some(h) = local.handles.get(&id) else {
            return failure(image, 6, 0);
        };
        let tid = image.tid;
        let locks = &mut local.locks;
        let mut cancelled = 0;
        if h.overlapped
            && let Some(table) = locks.tables.get_mut(h.data.key(&h.path))
        {
            cancelled = table.cancel(image, &mut self.sync, |p| {
                p.region.owner == id
                    && if current_thread {
                        p.tid == tid
                    } else {
                        ov == 0 || p.ov == ov
                    }
            });
            locks.count -= cancelled;
        }
        if cancelled + reads == 0 && !current_thread {
            return failure(image, 1168, 0);
        }
        Ok(1)
    }

    pub(super) fn lock_file(&mut self, op: &str, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [id, b, c, d, sp] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        let local = &mut *self.files;
        let Some(h) = local.handles.get(&id) else {
            return failure(image, 6, 0);
        };
        if h.access & (READ | WRITE) == 0 {
            return failure(image, 5, 0);
        }
        let fifth = image.read64(sp + 40)?;
        let (flags, len, ov) = match op {
            "LockFileEx" if c as u32 == 0 && b as u32 & !(EXCLUSIVE | FAIL_IMMEDIATELY) == 0 => {
                (b as u32, pair(d, fifth), image.read64(sp + 48)?)
            }
            "UnlockFileEx" if b as u32 == 0 => (0, pair(c, d), fifth),
            "LockFile" | "UnlockFile" => (EXCLUSIVE | FAIL_IMMEDIATELY, pair(d, fifth), 0),
            _ => return failure(image, 87, 0),
        };
        let (start, event) = if op.ends_with("Ex") {
            if ov == 0 {
                return failure(image, 87, 0);
            }
            if image
                .offset(ov, completion::layout().event as usize)
                .is_err()
            {
                return failure(image, 998, 0);
            }
            let event = if op == "LockFileEx" {
                if image.writable(ov, completion::layout().size).is_err() {
                    return failure(image, 998, 0);
                }
                let event = image.read_word(ov + completion::layout().event)?;
                if event & !1 != 0 && !self.sync.is_event(event & !1) {
                    return failure(image, 6, 0);
                }
                event
            } else {
                0
            };
            (image.read64(ov + completion::layout().offset)?, event)
        } else {
            (pair(b, c), 0)
        };
        // A zero-byte lock conflicts at its offset but requires a zero-byte unlock.
        let Some(last) = start.checked_add(len.saturating_sub(1)) else {
            return failure(image, 87, 0);
        };
        let region = Region {
            owner: id,
            start,
            last,
            zero: len == 0,
            exclusive: flags & EXCLUSIVE != 0,
        };
        let key = h.data.key(&h.path);
        let locks = &mut local.locks;
        if op.starts_with("Unlock") {
            return if locks.release(key, id, Some(region), image, &mut self.sync) {
                Ok(1)
            } else {
                handles::complete(image, NOT_LOCKED)
            };
        }
        if locks.count >= MAX_LOCKS {
            return failure(image, 167, 0);
        }
        let table = locks.tables.get_mut(key);
        let blocker = table.as_ref().and_then(|t| region.blocker(&t.active));
        if blocker.is_some() && flags & FAIL_IMMEDIATELY != 0 {
            report(image, ov, DENIED);
            return handles::complete(image, DENIED);
        }
        let completion = h
            .completion
            .as_ref()
            .filter(|_| ov != 0 && event & 1 == 0 && (blocker.is_some() || !h.skip_completion));
        if completion.is_some_and(|a| !a.reserve_locks(1)) {
            return failure(image, 8, 0);
        }
        let table = match table {
            Some(table) => table,
            None => locks.tables.entry(key.to_owned()).or_default(),
        };
        locks.count += 1;
        let Some(blocker) = blocker else {
            table.active.push(region);
            report(image, ov, 0);
            if let Some(association) = completion {
                self.sync.wake |= association.finish_lock(ov, 0);
            }
            if event & !1 != 0 {
                self.sync.signal(event & !1, true);
            }
            return Ok(1);
        };
        let result = Rc::new(Cell::new(None));
        table.pending.push(Pending {
            region,
            blocker,
            ov,
            event,
            tid: image.tid,
            completion: completion.cloned(),
            result: result.clone(),
        });
        report(image, ov, STATUS_PENDING);
        if event & !1 != 0 {
            self.sync.signal(event & !1, false);
        }
        if h.overlapped {
            return failure(image, 997, 0);
        }
        Ok(self.sync.park_file_lock(result, image.teb, u32::MAX))
    }

    pub(super) fn pending_file(
        &mut self,
        image: &mut Image,
        id: u64,
        ov: u64,
        out: u64,
        ms: u32,
    ) -> Result<u64> {
        if let Some(result) = self.files.io.wait(id, ov, out) {
            put32(image, out, 0)?;
            return Ok(self.sync.park_file_lock(result, image.teb, ms));
        }
        let h = &self.files.handles[&id];
        let Some(request) = self
            .files
            .locks
            .tables
            .get(h.data.key(&h.path))
            .and_then(|t| {
                t.pending
                    .iter()
                    .find(|p| p.region.owner == id && p.ov == ov)
            })
        else {
            return failure(image, 996, 0);
        };
        put32(image, out, 0)?;
        Ok(self
            .sync
            .park_file_lock(request.result.clone(), image.teb, ms))
    }
}
