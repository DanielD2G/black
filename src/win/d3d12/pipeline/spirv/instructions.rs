/// The literal string operand of OpExtInstImport for the GLSL instructions.
pub(super) const GLSL: [u32; 4] = [
    u32::from_le_bytes(*b"GLSL"),
    u32::from_le_bytes(*b".std"),
    u32::from_le_bytes(*b".450"),
    0,
];

pub(super) fn ops(w: &[u32]) -> impl Iterator<Item = &[u32]> {
    ops_from(w, 5).map(|(_, op)| op)
}

/// The instructions from a word on, and where each one starts.
pub(super) fn ops_from(w: &[u32], mut at: usize) -> impl Iterator<Item = (usize, &[u32])> {
    std::iter::from_fn(move || {
        let n = (w.get(at)? >> 16) as usize;
        let op = w.get(at..at + n)?;
        at += n;
        (n != 0).then_some((at - n, op))
    })
}

pub(super) fn emit(w: &mut Vec<u32>, code: u32, a: &[u32]) {
    w.push(((a.len() as u32 + 1) << 16) | code);
    w.extend_from_slice(a);
}

/// A value for each id of a module. A pass looks up an id for almost every
/// instruction, and the converter numbers them one after another.
#[derive(Default)]
pub(super) struct Ids<T>(Vec<T>);

impl<T: Copy + Default> Ids<T> {
    pub(super) fn of(words: &[u32]) -> Self {
        const MOST: u32 = 1 << 22; // SPIR-V allows no more.
        Self(vec![T::default(); words[3].min(MOST) as usize])
    }

    #[inline]
    pub(super) fn get(&self, id: u32) -> T {
        self.0.get(id as usize).copied().unwrap_or_default()
    }

    #[inline]
    pub(super) fn set(&mut self, id: u32, value: T) {
        if let Some(place) = self.0.get_mut(id as usize) {
            *place = value;
        }
    }
}
