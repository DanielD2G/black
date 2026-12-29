// What single descriptors of tables resolved to. The programs of a list share
// most of them, and D3D12 fixes the descriptors that a list uses when it executes.
use super::*;

const ENTRIES: usize = 4096;

#[derive(Clone, Copy)]
struct Entry {
    age: u64,
    start: u64,
    class: u64,
    item: Bound12,
}

#[derive(Default)]
pub(super) struct Known {
    entries: Vec<Entry>,
    stamp: u64,
    // An entry of another age is empty.
    age: u64,
    // Descriptors found and resolved, and those left from the last command.
    pub counts: [u64; 3],
}

/// All that a register adds to the descriptor. Zero if the descriptor has to be
/// resolved for each use, as those of buffers that shaders write.
#[inline]
pub(super) fn class(b: &Binding, limit: u32, unit: u8, volumes: bool) -> u64 {
    let writes_buffer = matches!(b.kind, 1 | 4) && b.descriptor != 3;
    if writes_buffer
        || cfg!(feature = "lab") && b.kind == 1
        || limit >= 1 << 17
        || b.stride >= 1 << 24
    {
        return 0;
    }
    1 | u64::from(b.kind) << 1
        | u64::from(b.descriptor & 15) << 4
        | u64::from(volumes) << 8
        | u64::from(unit) << 9
        | u64::from(limit) << 17
        | u64::from(b.stride) << 34
}

impl Known {
    /// Whether anything can be kept for the commands of this stamp.
    pub(super) fn enter(&mut self, stamp: u64) -> bool {
        static ENABLED: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var_os("BLACK_KNOWN12").is_none_or(|v| v != "0"));
        if stamp == 0 || !*ENABLED || !crate::trial::on(crate::trial::KNOWN) {
            return false;
        }
        if self.stamp != stamp {
            self.stamp = stamp;
            self.age += 1;
        }
        true
    }

    /// Something that descriptors name is gone.
    pub(super) fn forget(&mut self) {
        self.age += 1;
    }

    /// Items of the same age for the same descriptor are equal.
    pub(super) fn age(&self) -> u64 {
        self.age
    }

    fn slot(start: u64, class: u64) -> usize {
        let mixed = class.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 52;
        ((start / crate::win::DESCRIPTOR_BYTES12) ^ mixed) as usize % ENTRIES
    }

    #[inline]
    pub(super) fn find(&mut self, start: u64, class: u64) -> Option<Bound12> {
        let e = self.entries.get(Self::slot(start, class))?;
        let same = (e.age, e.start, e.class) == (self.age, start, class);
        self.counts[usize::from(!same)] += 1;
        same.then_some(e.item)
    }

    pub(super) fn keep(&mut self, start: u64, class: u64, item: Bound12) {
        if self.entries.is_empty() {
            let empty = Entry {
                age: 0,
                start: 0,
                class: 0,
                item,
            };
            self.entries = vec![empty; ENTRIES];
        }
        self.entries[Self::slot(start, class)] = Entry {
            age: self.age,
            start,
            class,
            item,
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(format: u32) -> Bound12 {
        Bound12 {
            resource: std::ptr::null(),
            format,
            sampler: [0; 13],
        }
    }

    #[test]
    fn an_entry_serves_its_register_until_the_list_or_a_resource_ends() {
        let mut known = Known::default();
        assert!(!known.enter(0));
        assert!(known.enter(7));
        assert!(known.find(64, 1).is_none());
        known.keep(64, 1, item(5));
        assert_eq!(known.find(64, 1).unwrap().format, 5);
        assert!(known.find(64, 3).is_none());
        assert!(known.find(128, 1).is_none());
        // Another descriptor in the same place of the table takes it.
        let far = 64 + ENTRIES as u64 * crate::win::DESCRIPTOR_BYTES12;
        known.keep(far, 1, item(6));
        assert!(known.find(64, 1).is_none());
        assert_eq!(known.find(far, 1).unwrap().format, 6);
        assert!(known.enter(7) && known.find(far, 1).is_some());
        known.forget();
        assert!(known.enter(7) && known.find(far, 1).is_none());
        known.keep(far, 1, item(6));
        assert!(known.enter(8) && known.find(far, 1).is_none());
    }

    #[test]
    fn a_register_that_reads_differently_has_another_class() {
        let base = Binding {
            stage: 1,
            kind: 0,
            descriptor: 7,
            stride: 16,
            count: 1,
            ..Default::default()
        };
        let of = |b: &Binding| class(b, 0, 0, false);
        assert_ne!(of(&base), 0);
        let others = [
            Binding { kind: 2, ..base },
            Binding {
                descriptor: 4,
                ..base
            },
            Binding { stride: 32, ..base },
        ];
        for other in &others {
            assert_ne!(of(other), of(&base));
        }
        assert_ne!(class(&base, 256, 0, false), of(&base));
        assert_ne!(class(&base, 0, 4, false), of(&base));
        assert_ne!(class(&base, 0, 0, true), of(&base));
        // The register and the stage change nothing.
        let elsewhere = Binding {
            stage: 0,
            reg: 3,
            space: 2,
            binding: 9,
            ..base
        };
        assert_eq!(of(&elsewhere), of(&base));
        // Shaders write these, and each use has to be noted.
        for (kind, descriptor) in [(1, 7), (1, 5), (4, 7)] {
            assert_eq!(
                of(&Binding {
                    kind,
                    descriptor,
                    ..base
                }),
                0
            );
        }
        let stored = of(&Binding {
            kind: 1,
            descriptor: 3,
            ..base
        });
        assert_eq!(stored == 0, cfg!(feature = "lab"));
    }
}
