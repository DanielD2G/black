use super::*;
use std::collections::VecDeque;

const APC_LIMIT: usize = 4096;

#[derive(Clone, Copy)]
struct Expiry {
    owner: usize,
    period: u32,
    absolute: u64,
}

#[derive(Clone, Copy)]
struct Call {
    at: Instant,
    callback: u64,
    data: u64,
    timer: Option<Expiry>,
    args: Option<[u64; 2]>,
}

impl Call {
    fn coalesce(&mut self, now: Instant) {
        if let Some(timer) = &mut self.timer
            && timer.period != 0
        {
            let at = last_tick(self.at, timer.period, now);
            if at > self.at {
                self.at = at;
                timer.absolute = 0;
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Queue {
    by_thread: BTreeMap<u32, VecDeque<Call>>,
    owners: BTreeMap<usize, u32>,
}

fn insert(queue: &mut VecDeque<Call>, call: Call) {
    if queue.back().is_none_or(|last| last.at <= call.at) {
        queue.push_back(call);
    } else {
        let index = queue.partition_point(|queued| queued.at <= call.at);
        queue.insert(index, call);
    }
}

impl Queue {
    pub(super) fn can_arm(&self, obj: &Rc<Object>, tid: u32) -> bool {
        self.by_thread
            .get(&tid)
            .is_none_or(|queue| queue.len() < APC_LIMIT)
            || self.owners.get(&(Rc::as_ptr(obj) as usize)) == Some(&tid)
    }

    pub(super) fn arm(
        &mut self,
        obj: &Rc<Object>,
        tid: u32,
        (at, absolute): (Instant, u64),
        period: u32,
        callback: u64,
        data: u64,
    ) {
        let owner = Rc::as_ptr(obj) as usize;
        self.owners.insert(owner, tid);
        insert(
            self.by_thread.entry(tid).or_default(),
            Call {
                at,
                callback,
                data,
                args: None,
                timer: Some(Expiry {
                    owner,
                    period,
                    absolute,
                }),
            },
        );
    }

    pub(super) fn cancel(&mut self, obj: &Rc<Object>, closing: bool) {
        let owner = Rc::as_ptr(obj) as usize;
        let Some(tid) = self.owners.remove(&owner) else {
            return;
        };
        let queue = self.by_thread.get_mut(&tid).unwrap();
        let index = queue
            .iter()
            .position(|call| call.timer.is_some_and(|t| t.owner == owner))
            .unwrap();
        let mut call = queue.remove(index).unwrap();
        // Wine holds the owner alive for an already queued APC, even after CloseHandle.
        if let Some(now) = closing.then(Instant::now)
            && call.at <= now
        {
            call.coalesce(now);
            let timer = call.timer.as_mut().unwrap();
            timer.owner = 0;
            timer.period = 0;
            insert(queue, call);
        } else if queue.is_empty() {
            self.by_thread.remove(&tid);
        }
    }

    fn pop(
        &mut self,
        tid: u32,
        clock: Instant,
        now: Instant,
    ) -> Option<(u64, u64, Option<[u64; 2]>)> {
        let queue = self.by_thread.get_mut(&tid)?;
        loop {
            if queue.front()?.at > now {
                return None;
            }
            let mut call = queue.pop_front()?;
            let mut ticks = None;
            call.coalesce(now);
            if let Some(timer) = call.timer {
                if queue.front().is_some_and(|next| next.at < call.at) {
                    insert(queue, call);
                    continue;
                }
                ticks = Some(if timer.absolute != 0 {
                    timer.absolute
                } else {
                    ((call.at.saturating_duration_since(clock).as_nanos() / 100) as u64)
                        .wrapping_neg()
                });
                if timer.period != 0 {
                    call.at += Duration::from_millis(u64::from(timer.period));
                    call.timer = Some(Expiry {
                        absolute: 0,
                        ..timer
                    });
                    insert(queue, call);
                } else {
                    self.owners.remove(&timer.owner);
                }
            }
            if queue.is_empty() {
                self.by_thread.remove(&tid);
            }
            let args = ticks.map(|t| [t as u32 as u64, t >> 32]).or(call.args);
            return Some((call.callback, call.data, args));
        }
    }
}

impl Sync {
    pub(crate) fn apc_deadline(&self, tid: u32) -> Option<Instant> {
        Some(self.apcs.by_thread.get(&tid)?.front()?.at)
    }

    pub(super) fn has_apc(
        &self,
        tid: u32,
        now: &mut Option<Instant>,
        until: Option<Instant>,
    ) -> bool {
        // A late return to the scheduler must not let a later APC interrupt
        // an already expired wait. Leave it queued for the next alertable call.
        self.apc_deadline(tid).is_some_and(|at| {
            until.is_none_or(|end| at <= end) && at <= *now.get_or_insert_with(Instant::now)
        })
    }

    pub(super) fn discard_apcs(&mut self, tid: u32) {
        if let Some(queue) = self.apcs.by_thread.remove(&tid) {
            for timer in queue.iter().filter_map(|call| call.timer) {
                self.apcs.owners.remove(&timer.owner);
            }
        }
    }

    pub(in crate::win) fn queue_apc(&mut self, cpu: &Cpu, image: &mut Image) -> Result<u64> {
        let [callback, handle, data] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let tid = match self.thread_state(image.tid, handle, SET_CONTEXT) {
            Ok((tid, None)) => tid,
            Ok((_, Some(_))) => return failure(image, 31, 0),
            Err(error) => return failure(image, error, 0),
        };
        self.enqueue_callback(tid, callback, data, None, image)
    }

    pub(in crate::win) fn can_queue(&self, tid: u32) -> bool {
        self.apcs
            .by_thread
            .get(&tid)
            .is_none_or(|q| q.len() < APC_LIMIT)
    }

    pub(in crate::win) fn enqueue_callback(
        &mut self,
        tid: u32,
        callback: u64,
        data: u64,
        args: Option<[u64; 2]>,
        image: &mut Image,
    ) -> Result<u64> {
        if image.callable(callback).is_err() {
            return failure(image, 87, 0);
        }
        let queue = self.apcs.by_thread.entry(tid).or_default();
        if queue.len() >= APC_LIMIT {
            return failure(image, 8, 0);
        }
        insert(
            queue,
            Call {
                at: Instant::now(),
                callback,
                data,
                timer: None,
                args,
            },
        );
        self.index.notify(Key::Apc(tid));
        self.wake |= tid != image.tid;
        Ok(1)
    }
}

impl System {
    pub(crate) fn pop_apc(&mut self, tid: u32) -> Option<(u64, u64, Option<[u64; 2]>)> {
        if self.sync.apcs.by_thread.is_empty() {
            return None;
        }
        self.sync.apcs.pop(tid, self.clock, Instant::now())
    }

    pub(in crate::win) fn wait_ex(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
    ) -> Result<u64> {
        let alertable = match op {
            "SleepEx" => cpu.gpr[2] as u32 != 0,
            "WaitForSingleObjectEx" => cpu.gpr[8] as u32 != 0,
            "WaitForMultipleObjectsEx" => image.read64(cpu.gpr[4] + 40)? as u32 != 0,
            "MsgWaitForMultipleObjectsEx" => image.read64(cpu.gpr[4] + 40)? & 2 != 0,
            _ => unreachable!(),
        };
        let result = self.synchronize(op, cpu, image)?;
        if alertable
            && (self.sync.pending.is_some() || result == WAIT_TIMEOUT || op == "SleepEx")
            && self.sync.has_apc(
                image.tid,
                &mut None,
                self.sync.pending.as_ref().and_then(|wait| wait.until),
            )
        {
            self.sync.pending = None;
            self.sync.yielding = false;
            self.sync.deliver_apcs = true;
            return Ok(WAIT_IO_COMPLETION);
        }
        if let Some(wait) = &mut self.sync.pending {
            wait.alertable = alertable;
        }
        Ok(result)
    }
}

#[test]
fn timer_apc_coalesces_to_the_latest_tick_in_queue_order() {
    let mut queue = Queue::default();
    let timer = Object::new(State::Timer(Timer::default()), None);
    let other = Object::new(State::Timer(Timer::default()), None);
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    queue.arm(&timer, 1, (at(10), 0), 10, 42, 11);
    queue.arm(&other, 1, (at(25), 0x12345678_9abcdef0), 0, 42, 22);
    assert_eq!(queue.pop(1, start, at(9)), None);
    assert_eq!(
        queue.pop(1, start, at(37)),
        Some((42, 22, Some([0x9abcdef0, 0x12345678])))
    );
    assert_eq!(
        queue.pop(1, start, at(37)),
        Some((42, 11, Some([(-300_000i32) as u32 as u64, u32::MAX as u64])))
    );
    assert_eq!(queue.pop(1, start, at(39)), None);
    assert_eq!(
        queue.pop(1, start, at(40)),
        Some((42, 11, Some([(-400_000i32) as u32 as u64, u32::MAX as u64])))
    );
    queue.cancel(&timer, false);
    assert!(queue.by_thread.is_empty() && queue.owners.is_empty());
}
