use crate::hash::Numbers;

// Keys stay numeric in both the native and dispatcher hot paths. Resolve
// symbols once per distinct key only when publishing a complete window.
#[derive(Default)]
pub(crate) struct Calls {
    pub(crate) active: bool,
    // Count entries at dispatch, even when an off-lock job completes in a later frame.
    pub(crate) entered: u64,
    pub(crate) imports: Numbers<(u32, u64), [u64; 2]>,
    pub(crate) sleeps: Numbers<(u32, u64, &'static str, u32), u64>,
}

impl Calls {
    #[inline]
    pub(crate) fn fast(&mut self, tid: u32, ip: u64, n: u64) {
        self.entered += n;
        self.imports.entry((tid, ip)).or_default()[0] += n;
    }
}
