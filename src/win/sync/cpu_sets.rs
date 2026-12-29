//! The processors that the program prefers for its threads. Black tells them
//! apart as it does for `SetThreadAffinityMask`, and Android decides the rest.
use super::*;
use processor::FIRST_CPU_SET as FIRST;

/// Rights that a handle can have, any of which is enough.
const PROCESS_SET: u32 = 0x5200_2200;
const PROCESS_QUERY: u32 = 0x9200_1400;

pub(super) fn write(image: &mut Image, at: u64, values: &[u32]) -> bool {
    let Ok(p) = image.writable(at, 4 * values.len()) else {
        return false;
    };
    let words = image.mem[p..p + 4 * values.len()].as_chunks_mut::<4>().0;
    for (word, value) in words.iter_mut().zip(values) {
        *word = value.to_le_bytes();
    }
    true
}

/// The processors of a list of numbers.
fn selection(image: &Image, list: u64, count: u32) -> std::result::Result<u64, u32> {
    if list == 0 {
        return if count == 0 { Ok(0) } else { Err(87) };
    }
    let bytes = 4 * count as usize;
    let p = image.offset(list, bytes).map_err(|_| 998u32)?;
    let ids = image.mem[p..p + bytes].as_chunks::<4>().0;
    ids.iter().try_fold(0, |all, id| {
        let id = u32::from_le_bytes(*id).wrapping_sub(FIRST);
        (id < processor::shown()).then(|| all | 1 << id).ok_or(87)
    })
}

/// The numbers of some processors, as `GetThreadSelectedCpuSets` gives them.
fn numbers(image: &mut Image, chosen: u64, [list, count, needed]: [u64; 3]) -> Result<u64> {
    let ids: Vec<_> = (0..64)
        .filter(|i| chosen >> i & 1 != 0)
        .map(|i| FIRST + i)
        .collect();
    let error = if !write(image, needed, &[ids.len() as u32]) {
        998
    } else if list == 0 && count as u32 != 0 {
        87
    } else if ids.len() > count as u32 as usize {
        122
    } else if !write(image, list, &ids) && !ids.is_empty() {
        998
    } else {
        return Ok(1);
    };
    failure(image, error, 0)
}

impl Sync {
    /// The processors where a thread runs. Those that it prefers do not count
    /// if its mask has none of them.
    pub(super) fn processors(&self, tid: u32) -> u64 {
        let own = self.selected.get(&tid).copied().unwrap_or(0);
        let chosen = if own == 0 { self.processors } else { own };
        let mask = self.affinity.get(&tid).copied();
        let mask = mask.unwrap_or_else(processor::mask);
        if mask & chosen == 0 {
            mask
        } else {
            mask & chosen
        }
    }

    /// The number of a thread that did not end, if the handle has these rights.
    pub(super) fn living(
        &self,
        image: &Image,
        handle: u64,
        rights: u32,
    ) -> std::result::Result<u32, u32> {
        match self.thread_state(image.tid, handle, rights)? {
            (tid, None) => Ok(tid),
            _ => Err(5),
        }
    }
}

impl System {
    /// Whether the handle is of this process and allows one of these.
    fn own_process(&self, handle: u64, rights: u32) -> std::result::Result<(), u32> {
        match self.startup.process_handles.get(&handle) {
            Some(granted) if granted & rights == 0 => Err(5),
            None if !matches!(handle, u64::MAX | 0xffff_ffff) => Err(6),
            _ => Ok(()),
        }
    }

    pub(in crate::win) fn cpu_sets(
        &mut self,
        cpu: &mut Cpu,
        image: &mut Image,
        op: &str,
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if op == "GetSystemCpuSetInformation" {
            let flags = image.read64(cpu.gpr[4] + 40)? as u32;
            if d != 0
                && let Err(code) = self.own_process(d, PROCESS_QUERY)
            {
                return failure(image, code, 0);
            }
            return if flags == 0 {
                processor::cpu_sets(image, a, b as u32, c)
            } else {
                failure(image, 87, 0)
            };
        }
        let process = op.ends_with("ProcessDefaultCpuSets");
        let set = op.starts_with("Set");
        let thread = if process {
            let rights = if set { PROCESS_SET } else { PROCESS_QUERY };
            self.own_process(a, rights).map(|()| 0)
        } else {
            let rights = if set { SET_INFO } else { QUERY_INFO };
            self.sync.living(image, a, rights)
        };
        let tid = match thread {
            Ok(tid) => tid,
            Err(code) => return failure(image, code, 0),
        };
        if !set {
            let own = self.sync.selected.get(&tid).copied().unwrap_or(0);
            let chosen = if process { self.sync.processors } else { own };
            return numbers(image, chosen, [b, c, d]);
        }
        let chosen = match selection(image, b, c as u32) {
            Ok(chosen) => chosen,
            Err(code) => return failure(image, code, 0),
        };
        if process {
            self.sync.processors = chosen;
        } else if chosen == 0 {
            self.sync.selected.remove(&tid);
        } else {
            self.sync.selected.insert(tid, chosen);
        }
        cpu.processor = self.sync.current_processor(image.tid).into();
        Ok(1)
    }
}
