use super::*;

// MMCSS registrations belong to guest threads, which can migrate between host workers.
#[derive(Default)]
pub(super) struct Tasks {
    next: u32,
    registrations: BTreeMap<u64, (u32, u32, i32)>,
}

fn fail(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

impl System {
    pub(in crate::win) fn avrt(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [a, b] = [cpu.gpr[1], cpu.gpr[2]];
        let tasks = &mut self.audio.tasks;
        if op.starts_with("AvSetMmThreadCharacteristics") {
            if a == 0 || !string(img, a, op.ends_with('W')).is_ok_and(|v| !v.is_empty()) {
                return fail(img, 1550);
            }
            let Ok(at) = img.writable(b, 4) else {
                return fail(img, 6);
            };
            let mut index = u32::from_le_bytes(img.mem[at..at + 4].try_into().unwrap());
            tasks
                .registrations
                .retain(|_, (tid, _, _)| self.sync.has_live_thread(*tid));
            if index != 0 && !tasks.registrations.values().any(|v| v.1 == index) {
                return fail(img, 1551);
            }
            tasks.next = tasks.next.wrapping_add(1).max(1);
            if index == 0 {
                index = tasks.next;
            }
            let handle = 0x4156_0000_0000 + u64::from(tasks.next);
            tasks.registrations.insert(handle, (img.tid, index, 0));
            img.mem[at..at + 4].copy_from_slice(&index.to_le_bytes());
            return Ok(handle);
        }
        let Some((tid, _, priority)) = tasks.registrations.get_mut(&a) else {
            return fail(img, 6);
        };
        if *tid != img.tid {
            return fail(img, 6);
        }
        if op == "AvRevertMmThreadCharacteristics" {
            tasks.registrations.remove(&a);
        } else {
            if !(-2..=2).contains(&(b as i32)) {
                return fail(img, 87);
            }
            *priority = b as i32;
        }
        Ok(1)
    }
}
