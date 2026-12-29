use super::*;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering, fence};
use std::sync::{Arc, LazyLock};
use std::time::Instant;

const MAX_PACKETS: usize = 65536;
const ABANDONED_WAIT: u32 = 735;
const WAIT_TIMEOUT: u32 = 258;

/// File requests can outlive their issuing thread. Keep the guest address in
/// requests and completion packets, and access the fields in the guest layout.
/// The offset is always 64 bits. The other fields are pointer-sized.
pub(in crate::win) struct Overlapped {
    pub count: u64,
    pub offset: u64,
    pub event: u64,
    pub size: usize,
}

pub(in crate::win) fn layout() -> Overlapped {
    let word = u64::from(crate::wow::word());
    Overlapped {
        count: word,
        offset: 2 * word,
        event: 2 * word + 8,
        size: (3 * word + 8) as usize,
    }
}

/// Say in its OVERLAPPED how far an I/O has come. The program may watch the
/// status without a call, and must find the count and the data by then.
pub(in crate::win) fn progress(image: &mut Image, ov: u64, status: u64, bytes: u64) -> Result<()> {
    image.put_word(ov + layout().count, bytes)?;
    fence(Ordering::Release);
    image.put_word(ov, status)
}

struct Packet {
    key: u64,
    ov: u64,
    bytes: u32,
    status: u32,
}

impl Packet {
    fn deferred(&self) -> bool {
        u64::from(self.status) == STATUS_PENDING
    }

    fn publish(&mut self, image: &mut Image) -> bool {
        if progress(image, self.ov, 0, self.bytes.into()).is_err() {
            return false;
        }
        self.status = 0;
        true
    }
}

struct Waiter {
    ticket: u64,
    packet: Option<Packet>,
}

#[derive(Default)]
struct Queue {
    packets: VecDeque<Packet>,
    waiters: Vec<Waiter>,
    next_ticket: u64,
    // Undelivered locks and assigned packets share the port's packet quota.
    reserved: usize,
}

impl Queue {
    fn reserve(&mut self, count: usize) -> bool {
        let extra = self.reserved + count;
        self.packets.len() + extra <= MAX_PACKETS && self.packets.try_reserve(extra).is_ok()
    }

    fn dispatch(&mut self) -> bool {
        // Wine assigns the oldest packet to the newest waiter before either thread resumes.
        if self.waiters.is_empty() || self.packets.is_empty() {
            return false;
        }
        let Some(waiter) = self.waiters.iter_mut().rev().find(|w| w.packet.is_none()) else {
            return false;
        };
        waiter.packet = self.packets.pop_front();
        self.reserved += 1;
        true
    }

    fn park(&mut self) -> u64 {
        self.next_ticket = self.next_ticket.wrapping_add(1);
        self.waiters.push(Waiter {
            ticket: self.next_ticket,
            packet: None,
        });
        self.next_ticket
    }

    fn unpark(&mut self, ticket: u64, expired: bool) -> bool {
        let i = self
            .waiters
            .iter()
            .position(|w| w.ticket == ticket)
            .unwrap();
        if self.waiters[i].packet.is_none() && !expired {
            return false;
        }
        if let Some(packet) = self.waiters.remove(i).packet {
            self.reserved -= 1;
            self.packets.push_front(packet);
        }
        true
    }
}

#[derive(Default)]
pub(in crate::win) struct Port {
    queue: RefCell<Queue>,
    closed: Cell<bool>,
    idle: Arc<Idle>,
    signal: sync::PortSignal,
}

/// When the dispatcher last found a port empty. A thread that polls without
/// waiting may repeat that answer for a moment, unless a packet arrived.
#[derive(Default)]
pub(crate) struct Idle(AtomicU64);

impl Idle {
    const SPAN: u64 = 20_000;

    fn now() -> u64 {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        START.elapsed().as_nanos() as u64 + 1
    }

    fn set(&self, empty: bool) {
        self.0
            .store(if empty { Self::now() } else { 0 }, Ordering::Release);
    }

    pub(crate) fn lasts(&self) -> bool {
        let since = self.0.load(Ordering::Acquire);
        since != 0 && Self::now().saturating_sub(since) < Self::SPAN
    }
}

#[derive(Clone)]
pub(in crate::win) struct Association {
    port: Weak<Port>,
    key: u64,
}

impl Association {
    pub(in crate::win) fn job_started(&self, pid: u32) -> bool {
        // JOB_OBJECT_MSG_NEW_PROCESS carries the PID as an opaque value.
        self.port.upgrade().is_some_and(|port| {
            !port.closed.get() && port.reserve() && port.post(6, self.key, pid.into())
        })
    }

    pub(super) fn reserve_locks(&self, count: usize) -> bool {
        let Some(port) = self.port.upgrade() else {
            return true;
        };
        let mut queue = port.queue.borrow_mut();
        if !queue.reserve(count) {
            return false;
        }
        queue.reserved += count;
        true
    }

    pub(super) fn finish_lock(&self, ov: u64, status: u64) -> bool {
        self.finish_io(ov, status, 0)
    }

    pub(super) fn release_read(&self) {
        if let Some(port) = self.port.upgrade() {
            port.queue.borrow_mut().reserved -= 1;
        }
    }

    pub(super) fn finish_io(&self, ov: u64, status: u64, bytes: u32) -> bool {
        let Some(port) = self.port.upgrade() else {
            return false;
        };
        port.queue.borrow_mut().reserved -= 1;
        !port.closed.get() && port.post_io(bytes, self.key, ov, status)
    }
}

impl Port {
    pub(in crate::win) fn ready(&self) -> bool {
        !self.queue.borrow().packets.is_empty()
    }

    pub(super) fn reserve(&self) -> bool {
        self.queue.borrow_mut().reserve(1)
    }

    pub(super) fn post(&self, bytes: u32, key: u64, ov: u64) -> bool {
        self.post_io(bytes, key, ov, 0)
    }

    pub(super) fn post_io(&self, bytes: u32, key: u64, ov: u64, status: u64) -> bool {
        self.idle.set(false);
        let mut queue = self.queue.borrow_mut();
        queue.packets.push_back(Packet {
            bytes,
            key,
            ov,
            status: status as u32,
        });
        queue.dispatch() | self.signal.set(!queue.packets.is_empty())
    }
}

impl Handle {
    pub(super) fn completion(&self, event: u64) -> Option<(Rc<Port>, u64)> {
        if event & 1 != 0 || self.skip_completion {
            return None;
        }
        let association = self.completion.as_ref()?;
        let port = association.port.upgrade()?;
        (!port.closed.get()).then_some((port, association.key))
    }
}

enum Output {
    One {
        bytes: u64,
        key: u64,
        ov: u64,
    },
    Batch {
        entries: u64,
        limit: usize,
        removed: u64,
    },
}

pub(in crate::win) struct Request {
    port: Rc<Port>,
    teb: u64,
    output: Output,
    status: Cell<Option<u64>>,
    ticket: Cell<Option<u64>>,
}

impl Drop for Request {
    fn drop(&mut self) {
        if let Some(ticket) = self.ticket.take() {
            self.port.idle.set(false);
            let mut queue = self.port.queue.borrow_mut();
            queue.unpark(ticket, true);
            if self.port.closed.get() {
                queue.packets.clear();
            } else {
                queue.dispatch();
            }
            self.port.signal.set(!queue.packets.is_empty());
        }
    }
}

impl Request {
    pub(in crate::win) fn removed(&self) -> Option<u64> {
        match self.output {
            Output::Batch { removed, .. } => Some(removed),
            Output::One { .. } => None,
        }
    }

    fn valid(&self, image: &Image, count: usize) -> bool {
        let writable = |p, n| image.writable(p, n).is_ok();
        match self.output {
            Output::One { bytes, key, ov } => {
                writable(bytes, 4) && writable(key, 8) && writable(ov, 8)
            }
            Output::Batch {
                entries,
                limit,
                removed,
            } => writable(entries, count.min(limit) * 32) && writable(removed, 4),
        }
    }

    pub(in crate::win) fn poll(&self, image: &mut Image, expired: bool) -> Result<Option<u64>> {
        let result = self.take(image, expired);
        self.port.signal.set(self.port.ready());
        result
    }

    fn take(&self, image: &mut Image, expired: bool) -> Result<Option<u64>> {
        let mut state = self.port.queue.borrow_mut();
        let closed = self.port.closed.get();
        if let Some(ticket) = self.ticket.get() {
            if !state.unpark(ticket, expired || closed) {
                return Ok(None);
            }
            self.ticket.set(None);
        }
        let queue = &mut state.packets;
        if !closed && queue.is_empty() && !expired {
            return Ok(None);
        }
        if !self.valid(image, queue.len().max(1)) {
            if !closed {
                state.dispatch();
            }
            put32(image, self.teb + 0x68, 998)?;
            return Ok(Some(0));
        }
        if queue.is_empty() {
            match self.output {
                Output::One { ov, .. } => image.put64(ov, 0)?,
                Output::Batch { removed, .. } => put32(image, removed, 0)?,
            }
            put32(
                image,
                self.teb + 0x68,
                if closed { ABANDONED_WAIT } else { WAIT_TIMEOUT },
            )?;
            return Ok(Some(0));
        }
        // Only real pending I/O owns an OVERLAPPED. Explicit posts carry opaque values.
        let count = match self.output {
            Output::One { .. } => 1,
            Output::Batch { limit, .. } => limit.min(queue.len()),
        };
        if count > 1
            && queue
                .iter()
                .take(count)
                .any(|p| p.deferred() && image.writable(p.ov, layout().offset as usize).is_err())
        {
            put32(image, self.teb + 0x68, 998)?;
            return Ok(Some(0));
        }
        for packet in queue.iter_mut().take(count).filter(|p| p.deferred()) {
            if !packet.publish(image) {
                put32(image, self.teb + 0x68, 998)?;
                return Ok(Some(0));
            }
            self.status.set(Some(if self.status.get().is_none() {
                packet.ov
            } else {
                0
            }));
        }
        match self.output {
            Output::One { bytes, key, ov } => {
                let packet = queue.pop_front().unwrap();
                put32(image, bytes, packet.bytes)?;
                image.put64(key, packet.key)?;
                image.put64(ov, packet.ov)?;
                if packet.status != 0 {
                    put32(
                        image,
                        self.teb + 0x68,
                        handles::io_error_code(u64::from(packet.status)),
                    )?;
                    return Ok(Some(0));
                }
            }
            Output::Batch {
                entries, removed, ..
            } => {
                let p = image.writable(entries, count * 32)?;
                for (out, packet) in image.mem[p..p + count * 32]
                    .as_chunks_mut::<32>()
                    .0
                    .iter_mut()
                    .zip(queue.drain(..count))
                {
                    out[0..8].copy_from_slice(&packet.key.to_le_bytes());
                    out[8..16].copy_from_slice(&packet.ov.to_le_bytes());
                    out[16..24].copy_from_slice(&u64::from(packet.status).to_le_bytes());
                    out[24..28].copy_from_slice(&packet.bytes.to_le_bytes());
                }
                put32(image, removed, count as u32)?;
            }
        }
        Ok(Some(1))
    }
}

impl Local {
    pub(in crate::win) fn job_port(&self, handle: u64, key: u64) -> Option<Association> {
        Some(Association {
            port: Rc::downgrade(self.ports.get(&handle)?),
            key,
        })
    }

    fn create_port(
        &mut self,
        image: &mut Image,
        file: u64,
        existing: u64,
        key: u64,
    ) -> Result<u64> {
        let handle = if file == u64::MAX {
            if existing != 0 {
                return failure(image, 87, 0);
            }
            None
        } else {
            let Some(handle) = self.handles.get_mut(&file) else {
                return failure(image, 6, 0);
            };
            if !handle.overlapped || handle.completion.is_some() {
                return failure(image, 87, 0);
            }
            Some(handle)
        };
        let id = if existing == 0 {
            let Some(id) = (0x5000..0x6000)
                .step_by(4)
                .find(|id| !self.ports.contains_key(id))
            else {
                return failure(image, 4, 0);
            };
            self.ports.insert(id, Rc::default());
            id
        } else if self.ports.contains_key(&existing) {
            existing
        } else {
            return failure(image, 6, 0);
        };
        if let Some(h) = handle {
            let association = Association {
                port: Rc::downgrade(&self.ports[&id]),
                key,
            };
            if !self
                .locks
                .associate(h.data.key(&h.path), file, &association)
            {
                if existing == 0 {
                    self.ports.remove(&id);
                }
                return failure(image, 8, 0);
            }
            h.completion = Some(association);
        }
        Ok(id)
    }

    pub(super) fn close_port(&mut self, id: u64, image: &mut Image, sync: &mut sync::Sync) {
        if let Some(port) = self.ports.remove(&id) {
            port.closed.set(true);
            port.idle.set(false);
            sync.close(id);
            let mut queue = port.queue.borrow_mut();
            for mut packet in queue.packets.drain(..) {
                if packet.deferred() {
                    packet.publish(image);
                }
            }
            for packet in queue.waiters.iter_mut().filter_map(|w| w.packet.as_mut()) {
                if packet.deferred() {
                    packet.publish(image);
                }
            }
            sync.wake |= !queue.waiters.is_empty();
        }
    }
}

impl System {
    pub(crate) fn completion_port(
        &mut self,
        op: &str,
        cpu: &Cpu,
        image: &mut Image,
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match op {
            "CreateIoCompletionPort" => {
                let id = self.files.create_port(image, a, b, c)?;
                if let Some(port) = self.files.resident().ports.get(&id) {
                    self.sync.publish_port(id, &port.signal, port.ready());
                }
                return Ok(id);
            }
            "SetFileCompletionNotificationModes" => {
                let Some(h) = self.files.handles.get_mut(&a) else {
                    return failure(image, 6, 0);
                };
                let flags = b as u8;
                if flags & !3 != 0 || flags & 1 != 0 && !h.overlapped {
                    return failure(image, 87, 0);
                }
                h.skip_completion |= flags & 1 != 0;
                return Ok(1);
            }
            _ => (),
        }
        let Some(port) = self.files.resident().ports.get(&a) else {
            if op == "GetQueuedCompletionStatus" && image.put64(d, 0).is_err() {
                return failure(image, 998, 0);
            }
            return failure(image, 6, 0);
        };
        let output = match op {
            "PostQueuedCompletionStatus" => {
                if !port.reserve() {
                    return failure(image, 8, 0);
                }
                self.sync.wake |= port.post(b as u32, c, d);
                return Ok(1);
            }
            "GetQueuedCompletionStatus" => Output::One {
                bytes: b,
                key: c,
                ov: d,
            },
            "GetQueuedCompletionStatusEx" if c as u32 != 0 => Output::Batch {
                entries: b,
                limit: (c as u32 as usize).min(MAX_PACKETS),
                removed: d,
            },
            _ => return failure(image, 87, 0),
        };
        let ms = image.read64(cpu.gpr[4] + 40)? as u32;
        let alertable =
            matches!(output, Output::Batch { .. }) && image.read64(cpu.gpr[4] + 48)? as u32 != 0;
        let request = Request {
            port: port.clone(),
            teb: image.teb,
            output,
            status: Cell::new(None),
            ticket: Cell::new(None),
        };
        if self.sync.interrupt_completion(image.tid, port, alertable) {
            if !request.valid(image, 1) {
                return failure(image, 998, 0);
            }
            self.sync.deliver_apcs = true;
            return Ok(0);
        }
        if let Some(result) = request.poll(image, ms == 0)? {
            if ms == 0 && result == 0 && !port.closed.get() && port.queue.borrow().waiters.is_empty()
            {
                port.idle.set(!port.ready());
                self.sync.idle_port = Some((a, port.idle.clone()));
            }
            return Ok(result);
        }
        if !request.valid(image, 1) {
            return failure(image, 998, 0);
        }
        request.ticket.set(Some(port.queue.borrow_mut().park()));
        Ok(self.sync.park_completion(request, ms, alertable))
    }
}

#[test]
fn a_packet_ends_the_remembered_empty_answer() {
    let port = Port::default();
    assert!(!port.idle.lasts());
    port.idle.set(true);
    assert!(port.idle.lasts());
    port.post(1, 2, 3);
    assert!(!port.idle.lasts());
}
