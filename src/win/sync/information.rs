//! What a program says about one of its threads and Black only has to remember:
//! how important its memory is and how much power it needs.
use super::cpu_sets::write;
use super::*;

const SET: u32 = 0x20;
const QUERY: u32 = 0x40;

#[derive(Clone, Copy)]
pub(super) struct Traits {
    memory: u32,
    /// Which mechanisms the program decides about, and which are on.
    throttling: [u32; 2],
    dynamic_code: u32,
    priority: i32,
    foreground: Option<(i32, u32)>,
}

impl Default for Traits {
    fn default() -> Self {
        Self {
            memory: 5,
            throttling: [0; 2],
            dynamic_code: 0,
            priority: 0,
            foreground: None,
        }
    }
}

fn values<const N: usize>(image: &Image, at: u64) -> Option<[u32; N]> {
    let p = image.offset(at, 4 * N).ok()?;
    let words = image.mem[p..p + 4 * N].as_chunks::<4>().0;
    Some(std::array::from_fn(|i| u32::from_le_bytes(words[i])))
}

impl System {
    pub(crate) fn set_thread_priority(
        &mut self,
        image: &mut Image,
        tid: u32,
        slot: &mut i32,
        priority: i32,
    ) -> Result<u64> {
        const BEGIN: i32 = 0x10000;
        const END: i32 = 0x20000;
        let mut traits = self.sync.traits.get(&tid).copied().unwrap_or_default();
        match priority {
            BEGIN | END if tid != image.tid => return failure(image, 87, 0),
            BEGIN => {
                if traits.foreground.is_some() {
                    return failure(image, 400, 0);
                }
                traits.foreground = Some((traits.priority, traits.memory));
                traits.memory = 1;
                if base_priority(self.priority_class, traits.priority) > 4 {
                    traits.priority = 4 - base_priority(self.priority_class, 0);
                }
            }
            END => {
                let Some((priority, memory)) = traits.foreground.take() else {
                    return failure(image, 401, 0);
                };
                traits.priority = priority;
                traits.memory = memory;
            }
            -15 | -2..=2 | 15 => traits.priority = priority,
            -7..=6 if self.priority_class == 0x100 => traits.priority = priority,
            _ => return failure(image, 87, 0),
        }
        *slot = traits.priority;
        if self.sync.has_live_thread(tid) {
            self.sync.traits.insert(tid, traits);
        }
        Ok(1)
    }

    pub(in crate::win) fn thread_information(
        &mut self,
        cpu: &Cpu,
        image: &mut Image,
        set: bool,
    ) -> Result<u64> {
        const MEMORY: u32 = 0;
        const PRIORITY: u32 = 1;
        const DYNAMIC_CODE: u32 = 2;
        const THROTTLING: u32 = 3;
        let [handle, class, data, size] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let class = class as u32;
        if class > THROTTLING || set && class == PRIORITY {
            return failure(image, 87, 0);
        }
        if size as u32 != if class == THROTTLING { 12 } else { 4 } {
            return failure(image, 24, 0);
        }
        let rights = if set { SET } else { QUERY };
        let tid = match self.sync.living(image, handle, rights) {
            Ok(tid) => tid,
            Err(code) => return failure(image, code, 0),
        };
        if !set {
            let traits = self.sync.traits.get(&tid).copied().unwrap_or_default();
            let [control, state] = traits.throttling;
            let done = match class {
                MEMORY => write(image, data, &[traits.memory]),
                PRIORITY => {
                    let base = base_priority(self.priority_class, traits.priority);
                    write(image, data, &[base as u32])
                }
                DYNAMIC_CODE => write(image, data, &[traits.dynamic_code]),
                _ => write(image, data, &[1, control, state]),
            };
            return if done { Ok(1) } else { failure(image, 998, 0) };
        }
        let mut traits = self.sync.traits.get(&tid).copied().unwrap_or_default();
        let valid = if class == THROTTLING {
            let Some([version, control, state]) = values(image, data) else {
                return failure(image, 998, 0);
            };
            traits.throttling = [control, state];
            version == 1 && control <= 1 && state & !control == 0
        } else {
            let Some([value]) = values(image, data) else {
                return failure(image, 998, 0);
            };
            if class == MEMORY {
                traits.memory = value;
                value <= 5
            } else {
                // A thread only decides this about itself.
                traits.dynamic_code = value;
                value <= 1 && tid == image.tid
            }
        };
        if !valid {
            return failure(image, 87, 0);
        }
        self.sync.traits.insert(tid, traits);
        Ok(1)
    }
}

/// The priority of a thread among those of all programs.
fn base_priority(class: u32, own: i32) -> i32 {
    let (base, lowest, highest): (i32, _, _) = match class {
        0x40 => (4, 1, 15),
        0x4000 => (6, 1, 15),
        0x8000 => (10, 1, 15),
        0x80 => (13, 1, 15),
        0x100 => (24, 16, 31),
        _ => (8, 1, 15),
    };
    match own {
        -15 => lowest,
        15 => highest,
        _ => base.saturating_add(own).clamp(lowest, highest),
    }
}
