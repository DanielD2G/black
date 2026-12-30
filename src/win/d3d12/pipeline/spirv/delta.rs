// What a draw takes over from the one before it. Most of them use the same
// pipeline and change a few of its root arguments, or none.
use super::*;

/// The command that the writes in the scratch were made for.
#[derive(Default)]
pub(super) struct Last {
    // A command that fails leaves nothing to the next one.
    live: bool,
    // Holds the pipeline's slots, so that no other pipeline can have the address.
    slots: Option<Arc<[Binding]>>,
    // The age of what the descriptors resolved to, see known.rs.
    age: u64,
    heaps: [(u64, u64); 2],
    keep_indexed: bool,
    // The writes of root constants point here.
    data: Vec<u32>,
    // The bindings whose writes the next command may leave as they are.
    kept: Vec<bool>,
    // Without the writes that follow from those of the descriptors.
    count: usize,
}

impl Last {
    fn enabled() -> bool {
        static ENABLED: std::sync::LazyLock<bool> =
            std::sync::LazyLock::new(|| std::env::var_os("BLACK_DELTA12").is_none_or(|v| v != "0"));
        *ENABLED
    }

    /// Leaves nothing to the next command.
    pub(super) fn end(&mut self) {
        self.live = false;
    }

    /// Whether this command can take over from the last one. Leaves the writes
    /// that it can use. An age of zero is that of commands that share nothing.
    pub(super) fn enter(
        &mut self,
        p: &Pipeline,
        tables: &roots::Tables,
        age: u64,
        keep_indexed: bool,
        writes: &mut Vec<Write>,
    ) -> bool {
        let live = std::mem::take(&mut self.live);
        let heaps = tables.heap_ids();
        let known = (self.slots.as_ref()).is_some_and(|slots| Arc::ptr_eq(slots, &p.slots));
        if live
            && known
            && (self.age, self.keep_indexed) == (age, keep_indexed)
            && self.heaps == heaps
            && self.data.len() == tables.data().len()
        {
            writes.truncate(self.count);
            return true;
        }
        if !known {
            self.slots = Some(Arc::clone(&p.slots));
        }
        (self.age, self.heaps, self.keep_indexed) = (age, heaps, keep_indexed);
        self.data.clear();
        self.data.extend_from_slice(tables.data());
        self.kept.clear();
        self.kept.resize(p.slots.len(), false);
        writes.clear();
        writes.reserve(p.slots.len());
        false
    }

    /// Whether the command changes nothing at all.
    pub(super) fn equals(&self, tables: &roots::Tables) -> bool {
        self.data == tables.data() && self.kept.iter().all(|&kept| kept)
    }

    /// The arguments of the last command, and its writes to go over.
    pub(super) fn patch<'a>(
        &'a mut self,
        p: &Pipeline,
        writes: &'a mut Vec<Write>,
    ) -> (&'a [u32], Patch<'a>) {
        let patch = Patch {
            writes,
            kept: &mut self.kept,
            next: 0,
            volumes: p.volume_sets != 0,
        };
        (&self.data, patch)
    }

    pub(super) fn update(&mut self, tables: &roots::Tables) {
        // In place, as the writes of the constants already have the address.
        self.data.copy_from_slice(tables.data());
    }

    pub(super) fn leave(&mut self, p: &Pipeline, count: usize) {
        self.count = count;
        // An array without a size has as many writes as its heap has descriptors.
        let fixed = p.resident || self.keep_indexed || p.indirect.is_empty();
        self.live = self.age != 0 && fixed && Self::enabled();
    }
}

/// The writes of a command, put over those of the last one. They come in the
/// same order, and each binding has as many as before.
pub(super) struct Patch<'a> {
    pub(super) writes: &'a mut Vec<Write>,
    kept: &'a mut [bool],
    next: usize,
    volumes: bool,
}

impl Patch<'_> {
    /// Passes over the binding if its writes can stay.
    pub(super) fn leave(&mut self, b: &Binding) -> bool {
        let kept = self.kept[b.binding as usize];
        if kept {
            self.next += b.count as usize;
        }
        kept
    }

    /// `lasts` tells that the same arguments always lead to this item.
    pub(super) fn put(&mut self, b: &Binding, element: u32, item: Bound12, lasts: bool) {
        let kept = &mut self.kept[b.binding as usize];
        *kept = lasts && (element == 0 || *kept) && self::lasts(b, &item, self.volumes);
        let write = Write {
            binding: b.binding,
            element,
            item,
        };
        match self.writes.get_mut(self.next) {
            Some(old) => *old = write,
            None => self.writes.push(write),
        }
        self.next += 1;
    }

    pub(super) fn end(self) {
        debug_assert_eq!(self.next, self.writes.len());
    }

    /// One null at dense index zero for every absent entry of an array.
    pub(super) fn put_first(&mut self, b: &Binding, item: Bound12) {
        let first = self.writes.partition_point(|w| w.binding < b.binding);
        self.writes.insert(
            first,
            Write {
                binding: b.binding,
                element: u32::MAX,
                item,
            },
        );
        self.next += 1;
    }
}

/// Whether nothing changes the item once it is written. Windows of volumes move
/// into a buffer of their own, the native side moves buffers that start where
/// the device cannot, and a clamped view selects a variant in every command.
fn lasts(b: &Binding, item: &Bound12, volumes: bool) -> bool {
    let d = &item.sampler;
    match b.descriptor {
        2 => d[9] == 0,
        3 => !volumes,
        4..=7 => d[3] == 0 || d[0] & 255 == 0,
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::win::DESCRIPTOR_BYTES12 as STRIDE;

    const GPU: u64 = 0x10000;

    fn pipeline(slots: &[Binding], sig: &roots::InputSignature) -> Result<Pipeline> {
        Ok(Pipeline {
            record: None,
            handle: PipelineId(std::ptr::null_mut()),
            plan: sig.spirv_plan(slots, false)?,
            slots: slots.into(),
            info: slots
                .iter()
                .map(|b| SlotInfo {
                    uniform: 256,
                    class: known::class(b, 256, 0, false),
                    ..Default::default()
                })
                .collect(),
            window_words: 0,
            indirect: Arc::new([]),
            volume_sets: 0,
            retain_indexed: false,
            by_slice: false,
            null_descriptors: false,
            resident: false,
            whole: [false; 2],
        })
    }

    fn told(scratch: &Scratch) -> Vec<(u32, u32, u64, u32, [u32; 13])> {
        let writes = scratch.writes.iter();
        writes
            .map(|w| {
                let i = &w.item;
                // The constants are in the scratch.
                let resource = match w.binding {
                    1 => unsafe { i.resource.cast::<u64>().read() },
                    _ => i.resource as u64,
                };
                (w.binding, w.element, resource, i.format, i.sampler)
            })
            .collect()
    }

    #[test]
    fn a_draw_resolves_the_arguments_that_changed_and_no_others() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let (heap, bytes) = (image.gs + 0x800, image.gs + 0x100);
        for i in 0..6 {
            let at = heap + i * STRIDE;
            image.put64(at, 3)?;
            image.put64(at + 8, GPU + i * 256)?;
            image.put64(at + 16, 256)?;
        }
        // A table, two constants, a constant buffer, a table of two and a buffer.
        let mut words = vec![1, 5, 24, 0, 0, 0];
        words.extend([0, 0, 84, 1, 0, 112, 2, 0, 124, 0, 0, 132, 3, 0, 160]);
        words.extend([1, 92, 2, 1, 0, 0, 0, 5, 0, 2, 1, 0]);
        words.extend([1, 140, 2, 2, 2, 0, 0, 0, 0]);
        let (staged, sig) = roots::Roots::staged(words, heap, 6)?;
        let mut g = d3d12::Graphics::default();
        (g.roots, g.recording) = (staged, true);
        let slot = |binding, kind, reg, count| Binding {
            stage: 1,
            kind,
            reg,
            count,
            binding,
            descriptor: if kind == 0 { 7 } else { 6 },
            ..Default::default()
        };
        let slots = [
            slot(0, 2, 0, 1),
            slot(1, 2, 5, 1),
            slot(2, 2, 1, 1),
            slot(3, 2, 2, 2),
            slot(4, 0, 0, 1),
        ];
        let first = pipeline(&slots, &sig)?;
        let second = pipeline(&slots, &sig)?;
        let buffer = Buffer {
            handle: 0,
            address: bytes,
            size: 6 * 256,
            srv_serial: None,
            home: None,
        };
        g.uploads.add(17, buffer, GPU);

        use d3d12::Method::*;
        let table = |i| 1 << 62 | (heap + i * STRIDE);
        let mut draws = Vec::new();
        let mut draw = |calls: &[(d3d12::Method, u64, u64, u64)], p| -> Result<()> {
            for &(method, slot, value, at) in calls {
                g.bind_root(None, [slot, value, at], method)?;
            }
            draws.push((p, g.roots.tables(&Pipeline::plan(p))?.unwrap()));
            Ok(())
        };
        draw(
            &[
                (SetGraphicsRootDescriptorTable, 0, table(0), 0),
                (SetGraphicsRoot32BitConstant, 1, 7, 0),
                (SetGraphicsRootConstantBufferView, 2, GPU + 256, 0),
                (SetGraphicsRootDescriptorTable, 3, table(1), 0),
                (SetGraphicsRootShaderResourceView, 4, GPU + 512, 0),
            ],
            &first,
        )?;
        draw(&[(SetGraphicsRoot32BitConstant, 1, 8, 1)], &first)?;
        let buffer = GPU + 768;
        draw(&[(SetGraphicsRootConstantBufferView, 2, buffer, 0)], &first)?;
        draw(&[(SetGraphicsRootDescriptorTable, 3, table(2), 0)], &first)?;
        draw(&[(SetGraphicsRoot32BitConstant, 1, 9, 1)], &second)?;
        draw(&[(SetGraphicsRoot32BitConstant, 1, 9, 0)], &first)?;
        draw(&[], &first)?;
        draw(&[(SetGraphicsRootShaderResourceView, 4, 0, 0)], &first)?;
        let stale = draws.len() - 1;

        let mut samples = Samples::default();
        samples.begin();
        let mut run = samples.prepare(&g.roots, &image, &g.uploads);
        let mut memory = memory::Memory::default();
        let surfaces = surfaces::Surfaces::default();
        // How many descriptors each one takes over.
        let mut resolve = |run: &mut Execution<'_>, (p, tables): &(&Pipeline, _), left| {
            let raw = std::ptr::null_mut();
            let tables: &Arc<roots::Tables> = tables;
            let before = run.residents.known.counts[2];
            p.resolve(raw, Some(tables), run, &surfaces, &mut memory, false)?;
            assert_eq!(run.residents.known.counts[2] - before, left);
            let patched = std::mem::take(&mut run.scratch);
            p.resolve(raw, Some(tables), run, &surfaces, &mut memory, false)?;
            assert_eq!(told(&patched), told(&run.scratch));
            assert_eq!(patched.writes.len(), 6);
            run.scratch = patched;
            Ok(())
        };
        for (d, left) in draws.iter().zip([0, 5, 5, 4, 0, 0, 6]) {
            resolve(&mut run, d, left)?;
        }
        let last = &draws[stale - 1];
        // Taking all the writes over must still leave them to the next draw.
        resolve(&mut run, last, 6)?;
        resolve(&mut run, last, 6)?;
        // Another list, and a resource that is gone.
        run.residents.begin();
        resolve(&mut run, last, 0)?;
        resolve(&mut run, last, 6)?;
        run.residents.forget();
        resolve(&mut run, last, 0)?;
        // A draw that fails, and one of a pipeline without arguments.
        let nil = std::ptr::null_mut();
        let mut memory = memory::Memory::default();
        let wrong = draws[stale].1.as_ref();
        let failed = first.resolve(nil, Some(wrong), &mut run, &surfaces, &mut memory, false);
        assert!(failed.is_err());
        resolve(&mut run, last, 0)?;
        resolve(&mut run, last, 6)?;
        let empty = pipeline(&[], &sig)?;
        empty.resolve(nil, None, &mut run, &surfaces, &mut memory, false)?;
        assert!(run.scratch.writes.is_empty());
        resolve(&mut run, last, 0)
    }

    #[test]
    fn a_native_null_only_follows_the_same_table_entry_and_register_class() -> Result<()> {
        let mut image = crate::tests::vm(&[0xc3]).image;
        let heap = image.gs + 0x800;
        // A null buffer SRV. A sampled image register cannot read its shape.
        image.put64(heap, 1)?;
        image.put64(heap + 8, 0)?;
        image.put64(heap + 16, 1 << 32)?;
        let words = vec![1, 1, 24, 0, 0, 0, 0, 0, 36, 1, 44, 0, 1, 0, 0, 0];
        let (staged, sig) = roots::Roots::staged(words, heap, 1)?;
        let mut g = d3d12::Graphics::default();
        (g.roots, g.recording) = (staged, true);
        g.bind_root(
            None,
            [0, 1 << 62 | heap, 0],
            d3d12::Method::SetGraphicsRootDescriptorTable,
        )?;
        let mut samples = Samples::default();
        samples.begin();
        let mut memory = memory::Memory::default();
        let surfaces = surfaces::Surfaces::default();
        for descriptor in [2, 7] {
            let b = Binding {
                stage: 1,
                count: 1,
                descriptor,
                ..Default::default()
            };
            let mut p = pipeline(&[b], &sig)?;
            p.null_descriptors = true;
            let tables = g.roots.tables(&Pipeline::plan(&p))?.unwrap();
            let mut run = samples.prepare(&g.roots, &image, &g.uploads);
            let class = known::class(&b, 256, 0, false);
            let raw = std::ptr::null_mut();
            p.resolve(raw, Some(&tables), &mut run, &surfaces, &mut memory, false)?;
            assert!(
                run.residents
                    .known
                    .find(heap, class)
                    .unwrap()
                    .resource
                    .is_null()
            );
            let before = run.residents.known.counts[2];
            p.resolve(raw, Some(&tables), &mut run, &surfaces, &mut memory, false)?;
            assert_eq!(run.residents.known.counts[2], before + 1);
            assert!(run.scratch.writes[0].item.resource.is_null());
            run.residents.begin();
            let stamp = run.residents.stamp();
            run.residents.known.enter(stamp);
            assert!(run.residents.known.find(heap, class).is_none());
        }
        Ok(())
    }

    #[test]
    fn items_that_are_changed_after_they_are_written_do_not_last() {
        let of = |descriptor, words: &[(usize, u32)], volumes| {
            let mut item = Bound12 {
                resource: std::ptr::null(),
                format: 0,
                sampler: [0; 13],
            };
            for &(i, value) in words {
                item.sampler[i] = value;
            }
            let b = Binding {
                descriptor,
                ..Default::default()
            };
            lasts(&b, &item, volumes)
        };
        assert!(of(2, &[], true) && !of(2, &[(9, 1)], false));
        assert!(of(3, &[], false) && !of(3, &[], true));
        for descriptor in 4..=7 {
            assert!(of(descriptor, &[(0, 512), (3, 1)], false));
            assert!(of(descriptor, &[(0, 516)], false));
            assert!(!of(descriptor, &[(0, 516), (3, 1)], false));
        }
        assert!(of(0, &[(0, 1), (3, 1)], false));
    }
}
