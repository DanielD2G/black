//! The baseline emitter can embed addresses of host helpers. Persist only
//! authenticated guest source spans, never its generated machine code.
//! Each warm VM has its own thread that compiles them ahead of the program. What
//! it has not reached the program compiles itself: waking another thread and
//! waiting for it takes longer.
use super::{Hash, disk::Store};
use crate::arm;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    thread,
};

const LIMIT: usize = 4096;
type Ready = Mutex<HashMap<u64, (Vec<u8>, arm::Batch)>>;

/// Compiles the saved spans until the VM that asked for them ends.
fn compile_ahead(store: Store, id: Hash) -> Option<Arc<Ready>> {
    let ready = Arc::<Ready>::default();
    let results = Arc::downgrade(&ready);
    let configure = crate::jit2::compiler::background();
    let tso = crate::tso::mode();
    thread::Builder::new()
        .name("black-baseline".into())
        .spawn(move || {
            crate::tso::with_mode(tso, || {
                configure();
                let file = store.baseline(id);
                for slot in 0..file.len().min(LIMIT) {
                    let Some(mut span) = file.read(slot as u32) else {
                        continue;
                    };
                    if !(9..=1032).contains(&span.len()) {
                        continue;
                    }
                    let ip = u64::from_le_bytes(span.drain(..8).as_slice().try_into().unwrap());
                    let batch = arm::compile(ip, &span, false, None);
                    let Some(results) = results.upgrade() else {
                        return;
                    };
                    if let Ok(batch) = batch {
                        results.lock().unwrap().insert(ip, (span, batch));
                    }
                }
            })
        })
        .ok()?;
    Some(ready)
}

pub(crate) struct Baseline {
    id: Hash,
    store: Store,
    ready: Option<Arc<Ready>>,
    spans: HashMap<u64, Vec<u8>>,
}

impl Baseline {
    pub(super) fn new(store: &Store, id: Hash, warm: bool) -> Self {
        Self {
            id,
            store: store.clone(),
            ready: warm.then(|| compile_ahead(store.clone(), id)).flatten(),
            spans: HashMap::new(),
        }
    }

    /// What was compiled ahead for this address, if the code is still the same.
    pub(crate) fn take(&self, ip: u64, bytes: &[u8]) -> Option<arm::Batch> {
        let (span, batch) = self.ready.as_ref()?.lock().unwrap().remove(&ip)?;
        bytes.starts_with(&span).then_some(batch)
    }

    #[cfg(test)]
    pub(super) fn waiting(&self) -> usize {
        self.ready.as_ref().map_or(0, |r| r.lock().unwrap().len())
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
        self.ready.take();
        if !self.spans.is_empty() {
            let _ = self.save();
        }
    }
}
