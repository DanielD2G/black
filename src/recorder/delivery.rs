//! Join a guest call to its queue items and native batches. Identities are
//! recorder sequence numbers, never handles (reused), timestamps or wakeups.
//! A zero link means unknown, including work already queued when capture starts.
use std::cell::Cell;
use std::marker::PhantomData;

/// Stable on-disk discriminants. The call and the running item are independent:
/// the thread submitting a batch need not be the thread that queued its work.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u64)]
pub(crate) enum Mark {
    Call = 1, // guest tid << 32 | operation, return address, receiver
    Return = 2,
    Item = 3,      // kind, handle or payload, auxiliary payload
    Published = 4, // last item, number of lists, compute queue
    Notify = 5,
    Start = 6,
    Continue = 7,
    Leave = 8,
    Open = 10,   // batch, frame, native begin timestamp
    Submit = 11, // batch, frame, handoff to the driver
    Restore = 12,
    Ready = 13,
    Wake = 14,
    Acquired = 15,
    Accepted = 16,
    Flush = 17,
    Attempt = 19,
    FenceArgs = 20,
    WaitCovered = 22,
    DirectSignal = 23,
    Hold = 24,
    Release = 25,
    OrderedSignal = 26,
    Signal = 27,
    Heads = 28,     // running, graphics front, compute front
    Create = 29,    // handle, guest tid, kind
    FastClose = 30, // handle, guest tid, allocator
    Close = 31,
    Execute = 32, // handle, close id, item id
    CancelClose = 33,
    ReleaseCall = 34,
    HeldWait = 35,
    HeldSignal = 36,
    ResumeSignal = 37,
    CpuSignal = 38,
    WaitGraphics = 39,
    WaitCompute = 42,
    Satisfied = 43,
    PresentJob = 44,
    NotifyUnarmed = 45,
    Recording = 46, // handle, creation id, accepted close id
    Turn = 47,      // batch, frame, begin when the consumer enters an already open batch
}

#[repr(u64)]
pub(crate) enum Work {
    List = 1,
    End = 2,
    Signal = 3,
    Present = 4,
    Direct = 5,
}

thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static CURRENT: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
}

#[inline]
pub(crate) fn enabled() -> bool {
    #[cfg(test)]
    if tests::capturing() {
        return true;
    }
    super::enabled()
}

#[inline]
pub(crate) fn event(mark: Mark, a: u64, b: u64, c: u64) -> u64 {
    if !enabled() {
        return 0;
    }
    let (call, item) = CURRENT.get();
    #[cfg(test)]
    if let Some(id) = tests::push(mark, call, item, [a, b, c]) {
        return id;
    }
    super::emit(mark as u64, call, item, a, b, c)
}

#[inline]
pub(crate) fn item(work: Work, b: u64, c: u64) -> u64 {
    event(Mark::Item, work as u64, b, c)
}

/// Must unwind on the thread that entered it. Across a handoff, transport the
/// ID only and install a fresh scope on the worker.
#[must_use]
pub(crate) struct Scope {
    previous: (u64, u64),
    end: Option<Mark>,
    local: PhantomData<*mut ()>,
}

impl Scope {
    fn enter(context: (u64, u64), end: Option<Mark>) -> Self {
        Self {
            previous: CURRENT.replace(context),
            end,
            local: PhantomData,
        }
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        if let Some(end) = self.end {
            event(end, 0, 0, 0);
        }
        CURRENT.set(self.previous);
    }
}

/// Operations 1..5 are Execute, Present, QueueSignal, QueueWait and FenceSignal.
/// Add 10 for dispatcher preparation and 20 for the synchronous fallback.
#[inline]
pub(crate) fn call(
    op: u64,
    guest: u32,
    site: impl FnOnce() -> u64,
    receiver: u64,
) -> Option<Scope> {
    if op == 0 || !enabled() {
        return None;
    }
    let id = event(Mark::Call, u64::from(guest) << 32 | op, site(), receiver);
    Some(Scope::enter((id, 0), Some(Mark::Return)))
}

/// Dispatcher preparation uses qualified imports. The fallback receives bare
/// names. Keep string matching and the guest stack read off the disabled path.
#[inline]
pub(crate) fn dispatcher(
    method: &str,
    guest: u32,
    site: impl FnOnce() -> u64,
    regs: &[u64; 16],
) -> Option<Scope> {
    if !enabled() {
        return None;
    }
    let op = match method {
        "d3d12.dll!ExecuteCommandLists" => 11,
        "dxgi.dll!Present" | "dxgi.dll!Present1" => 12,
        "d3d12.dll!QueueSignal" => 13,
        "d3d12.dll!QueueWait" => 14,
        "ExecuteCommandLists" => 21,
        "Present" | "Present1" => 22,
        "QueueSignal" => 23,
        "QueueWait" => 24,
        "FenceSignal" => 25,
        _ => return None,
    };
    let scope = call(op, guest, site, regs[1])?;
    if matches!(op, 13 | 14 | 23 | 24) {
        event(Mark::FenceArgs, regs[1], regs[2], regs[8]);
    }
    Some(scope)
}

#[inline]
pub(crate) fn active(id: u64, phase: Mark) -> Option<Scope> {
    if !enabled() {
        return None;
    }
    let scope = Scope::enter((CURRENT.get().0, id), Some(Mark::Leave));
    event(phase, 0, 0, 0);
    Some(scope)
}

#[inline]
pub(crate) fn current_call() -> u64 {
    if enabled() { CURRENT.get().0 } else { 0 }
}

#[inline]
pub(crate) fn resume(call: u64) -> Option<Scope> {
    enabled().then(|| Scope::enter((call, 0), None))
}

#[unsafe(no_mangle)]
pub extern "C" fn black_delivery_enabled() -> i32 {
    i32::from(enabled())
}

#[unsafe(no_mangle)]
pub extern "C" fn black_delivery_open(batch: u64, frame: u64, attempt: u64, begin: u64) {
    event(Mark::Open, batch, frame, begin);
    event(Mark::Attempt, batch, frame, attempt);
}

#[unsafe(no_mangle)]
pub extern "C" fn black_delivery_submit(batch: u64, frame: u64, queued: u64) {
    event(Mark::Submit, batch, frame, queued);
}

/// Attach a sink only to participating test threads. No process-wide switches
/// or output files, so concurrent graphics tests retain the normal off path.
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    pub(crate) struct Row {
        pub id: u64,
        pub mark: Mark,
        pub call: u64,
        pub item: u64,
        pub args: [u64; 3],
    }

    #[derive(Clone, Default)]
    pub(crate) struct Capture(Arc<Mutex<Vec<Row>>>);

    thread_local! {
        static SINK: RefCell<Option<Capture>> = const { RefCell::new(None) };
    }

    impl Capture {
        pub(crate) fn run<T>(&self, run: impl FnOnce() -> T) -> T {
            struct Clear;
            impl Drop for Clear {
                fn drop(&mut self) {
                    SINK.take();
                }
            }
            assert!(SINK.replace(Some(self.clone())).is_none());
            let _clear = Clear;
            let _scope = Scope::enter((0, 0), None);
            run()
        }

        pub(crate) fn rows(&self) -> Vec<Row> {
            self.0.lock().unwrap().clone()
        }
    }

    pub(super) fn capturing() -> bool {
        SINK.with_borrow(Option::is_some)
    }

    pub(super) fn push(mark: Mark, call: u64, item: u64, args: [u64; 3]) -> Option<u64> {
        SINK.with_borrow(|sink| {
            let mut rows = sink.as_ref()?.0.lock().unwrap();
            let id = rows.len() as u64 + 1;
            rows.push(Row {
                id,
                mark,
                call,
                item,
                args,
            });
            Some(id)
        })
    }

    #[test]
    fn dispatcher_keeps_queue_and_fence_arguments_but_never_infers_a_submitter() {
        let capture = Capture::default();
        capture.run(|| {
            let mut regs = [0; 16];
            regs[1] = 0x100;
            regs[2] = 0x200;
            regs[8] = 12;
            {
                let _origin = dispatcher("d3d12.dll!QueueWait", 7, || 123, &regs);
                let id = item(Work::Signal, regs[2], regs[8]);
                let _turn = active(id, Mark::Start);
                black_delivery_open(42, 13, 90, 100);
            }
            // Idle submission occurs after the previous item's turn ended.
            black_delivery_submit(42, 13, 200);
        });
        let rows = capture.rows();
        assert_eq!(rows[0].args, [7 << 32 | 14, 123, 0x100]);
        assert_eq!(rows[1].mark, Mark::FenceArgs);
        assert_eq!(rows[1].call, rows[0].id);
        assert_eq!(rows[1].args, [0x100, 0x200, 12]);
        let submit = rows.last().unwrap();
        assert_eq!(submit.mark, Mark::Submit);
        assert_eq!((submit.call, submit.item), (0, 0));
    }

    #[test]
    fn nested_scopes_restore_context_and_never_inherit_missing_links() {
        let capture = Capture::default();
        capture.run(|| {
            assert!(call(0, 1, || unreachable!(), 0).is_none());
            let _call = call(1, 11, || 0x1234, 77);
            let origin = current_call();
            let id = item(Work::List, 99, 0);
            let _span = active(id, Mark::Start);
            {
                let _missing = resume(0);
                assert_eq!(current_call(), 0);
                let _flush = active(0, Mark::Flush);
                black_delivery_open(1, 2, 100, 110);
            }
            assert_eq!(current_call(), origin);
            black_delivery_submit(1, 2, 120);
        });
        let rows = capture.rows();
        let row = |mark| rows.iter().find(|r| r.mark == mark).unwrap();
        assert_eq!(row(Mark::Call).args, [11 << 32 | 1, 0x1234, 77]);
        assert_eq!(row(Mark::Open).call, 0);
        assert_eq!(row(Mark::Open).item, 0);
        assert_eq!(row(Mark::Submit).call, row(Mark::Call).id);
        assert_eq!(row(Mark::Submit).item, row(Mark::Item).id);
        assert_eq!(row(Mark::Return).item, 0);
    }
}
