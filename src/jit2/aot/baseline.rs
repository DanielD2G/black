//! The baseline emitter can embed addresses of host helpers. Persist only
//! authenticated guest source spans, never its generated machine code.
//! Each warm VM has its own compiler. A demand miss takes priority over
//! prefetch and never waits for another VM or the bulk tier-two queue.
use super::{Hash, disk::Store};
use crate::{arm, pe::Result};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, mpsc},
    thread,
};

const LIMIT: usize = 4096;
type Ready = Arc<Mutex<HashMap<u64, (Vec<u8>, arm::Batch)>>>;

struct Request {
    ip: u64,
    bytes: Vec<u8>,
    split: bool,
    reply: mpsc::Sender<Result<arm::Batch>>,
}

impl Request {
    fn run(self) {
        let _ = self
            .reply
            .send(arm::compile(self.ip, &self.bytes, self.split, None));
    }
}

struct Worker {
    ready: Ready,
    demand: mpsc::Sender<Request>,
}

impl Worker {
    fn start(store: Store, id: Hash) -> Option<Self> {
        let (demand, rx) = mpsc::channel::<Request>();
        let ready = Ready::default();
        let results = ready.clone();
        let configure = crate::jit2::compiler::background();
        let tso = crate::tso::mode();
        thread::Builder::new()
            .name("black-baseline".into())
            .spawn(move || {
                crate::tso::with_mode(tso, || {
                    configure();
                    let file = store.baseline(id);
                    for slot in 0..file.len().min(LIMIT) {
                        loop {
                            match rx.try_recv() {
                                Ok(request) => request.run(),
                                Err(mpsc::TryRecvError::Empty) => break,
                                Err(mpsc::TryRecvError::Disconnected) => return,
                            }
                        }
                        let Some(mut span) = file.read(slot as u32) else {
                            continue;
                        };
                        if !(9..=1032).contains(&span.len()) {
                            continue;
                        }
                        let ip = u64::from_le_bytes(span.drain(..8).as_slice().try_into().unwrap());
                        if let Ok(batch) = arm::compile(ip, &span, false, None) {
                            results.lock().unwrap().insert(ip, (span, batch));
                        }
                    }
                    drop(file);
                    for request in rx {
                        request.run();
                    }
                })
            })
            .ok()?;
        Some(Self { ready, demand })
    }

    fn compile(&self, ip: u64, bytes: &[u8]) -> Option<Result<arm::Batch>> {
        if let Some((span, batch)) = self.ready.lock().unwrap().remove(&ip)
            && bytes.starts_with(&span)
        {
            return Some(Ok(batch));
        }
        self.request(ip, bytes, false)
    }

    fn request(&self, ip: u64, bytes: &[u8], split: bool) -> Option<Result<arm::Batch>> {
        // The serial dispatcher still owns the guest and its mapping during
        // this request. Only the immutable input window crosses threads.
        let (reply, rx) = mpsc::channel();
        self.demand
            .send(Request {
                ip,
                bytes: bytes.to_vec(),
                split,
                reply,
            })
            .ok()?;
        rx.recv().ok()
    }
}

pub(crate) struct Baseline {
    id: Hash,
    store: Store,
    worker: Option<Worker>,
    spans: HashMap<u64, Vec<u8>>,
}

impl Baseline {
    pub(super) fn new(store: &Store, id: Hash, warm: bool) -> Self {
        Self {
            id,
            store: store.clone(),
            worker: if warm {
                Worker::start(store.clone(), id)
            } else {
                None
            },
            spans: HashMap::new(),
        }
    }

    pub(crate) fn compile(&self, ip: u64, bytes: &[u8]) -> Option<Result<arm::Batch>> {
        self.worker.as_ref()?.compile(ip, bytes)
    }

    pub(crate) fn retry(&self, ip: u64, bytes: &[u8]) -> Option<Result<arm::Batch>> {
        self.worker.as_ref()?.request(ip, bytes, true)
    }

    pub(crate) fn record(&mut self, ip: u64, bytes: &[u8]) {
        if self.spans.len() < LIMIT && (1..=1024).contains(&bytes.len()) {
            self.spans.insert(ip, bytes.to_vec());
        }
    }

    fn save(&self) -> std::io::Result<()> {
        let file = self.store.baseline(self.id);
        let mut output = file.writer()?;
        for (slot, (ip, bytes)) in self.spans.iter().enumerate() {
            let mut record = Vec::with_capacity(8 + bytes.len());
            record.extend(ip.to_le_bytes());
            record.extend(bytes);
            output.append(slot as u32, &record)?;
        }
        output.finish(&file)
    }
}

impl Drop for Baseline {
    fn drop(&mut self) {
        self.worker.take();
        if !self.spans.is_empty() {
            let _ = self.save();
        }
    }
}
