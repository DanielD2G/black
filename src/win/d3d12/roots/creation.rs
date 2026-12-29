//! Creates pipelines. Most of the time goes to reading and lowering the shaders, which
//! needs neither the device nor the world lock. So a thread that asks for a pipeline
//! first copies all that the call reads, and leaves the dispatcher to work on that.
//! Then the call runs again, finds what it needs and only has the device take it.
use super::library::{Key, MISMATCH, embedded, key, read64, stream};
use super::*;
use crate::hash::Numbers;
use dxgi::jobs::Job;
use pipeline::{Draft, Pso};
use std::cell::Cell;

/// Where a descriptor is while someone parses it. No program has memory there.
const DESC: u64 = 1 << 63;
const DESC_BYTES: usize = 656;
/// Larger shaders are not worth a copy. No pipeline accepts them.
const LARGEST_SHADER: u64 = 1 << 20;

/// `BLACK_PSO_JOBS12=0` creates pipelines with the world lock held all the time.
fn enabled() -> bool {
    static ENABLED: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var("BLACK_PSO_JOBS12").as_deref() != Ok("0"));
    *ENABLED
}

/// The device, to ask it only for what never changes. The threads of the program end
/// before it does.
#[derive(Clone, Copy)]
struct Constants(*mut c_void);
unsafe impl Send for Constants {}
unsafe impl Sync for Constants {}

/// What creations need to know. The dispatcher keeps it while someone else has the
/// device.
#[derive(Clone)]
pub(in crate::win::d3d12) struct Kit {
    device: u64,
    raw: Constants,
    gate: Arc<recorder::Gate>,
    caps: features::Caps,
    signatures: Numbers<u64, Named>,
}

impl Default for Kit {
    fn default() -> Self {
        Self {
            device: 0,
            raw: Constants(std::ptr::null_mut()),
            gate: Default::default(),
            caps: Default::default(),
            signatures: Default::default(),
        }
    }
}

impl Kit {
    pub(super) fn learn(&mut self, signature: u64, layout: &Arc<Layout>) {
        self.signatures
            .insert(signature, Named(Some(Arc::clone(layout))));
    }

    pub(super) fn forget(&mut self, signature: u64) {
        self.signatures.remove(&signature);
    }
}

impl Graphics {
    pub(super) fn kit_mut(&mut self) -> &mut Kit {
        Arc::make_mut(&mut self.kit)
    }

    /// Lets threads create pipelines on their own from now on.
    pub(in crate::win::d3d12) fn equip(&mut self) {
        let (device, raw) = (self.objects[Device as usize].address, self.raw);
        let (gate, caps) = (Arc::clone(&self.gate), self.capabilities.clone());
        let kit = self.kit_mut();
        (kit.device, kit.raw, kit.gate, kit.caps) = (device, Constants(raw), gate, caps);
    }
}

/// What the program passed, in the form of the first Direct3D 12 for both kinds of
/// calls, and apart from it the blob of an earlier run.
#[derive(Clone, PartialEq)]
struct Request {
    compute: bool,
    desc: [u8; DESC_BYTES],
    blob: (u64, u64),
}

enum Fault {
    Memory(String),
    Size,
    Stream,
}

impl From<String> for Fault {
    fn from(reason: String) -> Self {
        Self::Memory(reason)
    }
}

impl Request {
    fn read(img: &Image, method: &str, ptr: u64) -> std::result::Result<Self, Fault> {
        let mut desc = [0; DESC_BYTES];
        let compute = if matches!(method, "CreatePipelineState" | "LoadPipeline") {
            let size = img.read64(ptr)?;
            if size > 1 << 20 {
                return Err(Fault::Size);
            }
            let source = img.bytes(img.read64(ptr + 8)?, size as usize)?;
            stream(source, &mut desc).ok_or(Fault::Stream)?
        } else {
            let compute = matches!(method, "CreateComputePipelineState" | "LoadComputePipeline");
            let len = if compute { 56 } else { DESC_BYTES };
            desc[..len].copy_from_slice(img.bytes(ptr, len)?);
            compute
        };
        let cache = if compute { 32 } else { 632 };
        let blob = (read64(&desc, cache), read64(&desc, cache + 8));
        desc[cache..cache + 16].fill(0);
        Ok(Self {
            compute,
            desc,
            blob,
        })
    }

    fn signature(&self) -> u64 {
        read64(&self.desc, 0)
    }

    /// What the program hears if the blob is not of this pipeline.
    fn mismatch(&self, img: &dyn Guest, key: &Key) -> Result<Option<u64>> {
        let (address, size) = self.blob;
        if size == 0 {
            return Ok(None);
        }
        // Only a blob of this size can be ours, though of another pipeline.
        if size != key.len() as u64 {
            return Ok(Some(MISMATCH));
        }
        Ok((img.bytes(address, key.len())? != key.as_slice()).then_some(ARG))
    }
}

/// A request with all that its pipeline depends on.
struct Recipe<'a> {
    request: &'a Request,
    // Has what the descriptor points to.
    rest: &'a dyn Guest,
    signature: &'a Named,
    raw: *mut c_void,
    caps: &'a features::Caps,
}

impl Guest for Recipe<'_> {
    fn bytes(&self, address: u64, len: usize) -> Result<&[u8]> {
        match address.checked_sub(DESC) {
            Some(at) if at < DESC_BYTES as u64 => (self.request.desc)
                .get(at as usize..at as usize + len)
                .ok_or_else(|| "short D3D12 pipeline descriptor".into()),
            _ => self.rest.bytes(address, len),
        }
    }
}

impl Recipe<'_> {
    fn key(&self) -> Result<Key> {
        let Request { desc, compute, .. } = self.request;
        key(self.signature, self.rest, desc, *compute)
    }

    fn draft(&self) -> Result<Draft> {
        if self.request.compute {
            Draft::compute(self.signature, self, DESC, self.raw)
        } else {
            Draft::graphics(self.signature, self, DESC, self.raw, self.caps)
        }
    }
}

/// Copies of what a request points to, each at the address that it has there.
#[derive(Default)]
struct Copied {
    data: Vec<u8>,
    spans: Vec<(u64, std::ops::Range<usize>)>,
    // Something else was read, so what came out of it says nothing.
    missed: Cell<bool>,
}

impl Copied {
    fn add(&mut self, img: &Image, address: u64, len: usize) -> Option<()> {
        let bytes = Guest::bytes(img, address, len).ok()?;
        let start = self.data.len();
        self.data.extend_from_slice(bytes);
        self.spans.push((address, start..self.data.len()));
        Some(())
    }

    /// None if some of it cannot be read, or makes no sense. The dispatcher knows
    /// what to say about that.
    fn read(&mut self, img: &Image, request: &Request) -> Option<()> {
        let word = |at| read64(&request.desc, at);
        let shaders = 8..if request.compute { 24 } else { 88 };
        let shaders = shaders.step_by(16).map(|at| (word(at), word(at + 8)));
        let mut total = 0;
        for (_, size) in shaders.clone() {
            total += (size <= LARGEST_SHADER).then_some(size as usize)?;
        }
        // The rest is small.
        self.data.reserve(total + 4096);
        for (address, size) in shaders.filter(|&(_, size)| size != 0) {
            self.add(img, address, size as usize)?;
        }
        if request.blob.1 != 0 {
            self.add(img, request.blob.0, size_of::<Key>())?;
        }
        let elements = u64::from(library::read32(&request.desc, 560));
        if request.compute || elements == 0 {
            return Some(());
        }
        if elements > 32 {
            return None;
        }
        let first = word(552);
        self.add(img, first, elements as usize * 32)?;
        for at in 0..elements {
            let name = img.read64(first + at * 32).ok()?;
            let len = Guest::string(img, name).ok()?.chars().count();
            self.add(img, name, len + 1)?;
        }
        Some(())
    }
}

impl Guest for Copied {
    fn bytes(&self, address: u64, len: usize) -> Result<&[u8]> {
        let found = self.spans.iter().find_map(|(base, span)| {
            let at = usize::try_from(address.checked_sub(*base)?).ok()?;
            self.data[span.clone()].get(at..at.checked_add(len)?)
        });
        found.ok_or_else(|| {
            self.missed.set(true);
            "D3D12 pipeline data without a copy".into()
        })
    }
}

/// What a thread found out about a request on its own.
struct Answer {
    key: Result<Key>,
    draft: Option<Result<Draft>>,
}

impl Answer {
    fn find(recipe: &Recipe, expected: Option<Key>) -> Self {
        let key = recipe.key();
        // A different archive entry or blob ends the call before shader translation.
        let wanted = key.as_ref().is_ok_and(|key| {
            expected.is_none_or(|required| required == *key)
                && matches!(recipe.request.mismatch(recipe.rest, key), Ok(None))
        });
        let draft = wanted.then(|| recipe.draft());
        Self { key, draft }
    }
}

/// Answers for calls that are about to run again, one for each thread.
#[derive(Default)]
pub(in crate::win) struct Drafts {
    ready: Numbers<u32, (Request, Option<Answer>)>,
    // Fresh memory would cost the dispatcher a fault for each page of a copy.
    spare: Vec<Vec<u8>>,
}

impl Drafts {
    pub(super) fn discard(&mut self, tid: u32) {
        self.ready.remove(&tid);
    }

    fn copied(&mut self) -> Copied {
        Copied {
            data: self.spare.pop().unwrap_or_default(),
            ..Default::default()
        }
    }

    fn put(&mut self, tid: u32, request: Request, answer: Option<Answer>, mut data: Vec<u8>) {
        self.ready.insert(tid, (request, answer));
        if self.spare.len() < 4 && data.capacity() <= 2 << 20 {
            data.clear();
            self.spare.push(data);
        }
    }

    /// Forgets the answer in any case: the memory behind an equal request can change.
    fn take(&mut self, tid: u32, request: &Request) -> Option<Answer> {
        let (asked, answer) = self.ready.remove(&tid)?;
        answer.filter(|_| asked == *request)
    }
}

impl System {
    /// What a thread that creates a pipeline can do before it needs the device.
    /// None if it did that, or if the call has to run as it is.
    pub(in crate::win) fn draft_job12(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &Image,
    ) -> Option<Job> {
        let drafts = &mut self.dxgi.drafts;
        if !matches!(
            method,
            "CreateGraphicsPipelineState" | "CreateComputePipelineState" | "CreatePipelineState"
        ) {
            // The program left a creation without an end.
            if !drafts.ready.is_empty() && !Self::library_load12(method) {
                drafts.discard(img.tid);
            }
            return None;
        }
        if cpu.gpr[1] != self.gpu12.kit.device {
            return None;
        }
        self.draft12(method, img, cpu.gpr[2], cpu.gpr[8], None)
    }

    pub(in crate::win::d3d12) fn library_load12(method: &str) -> bool {
        matches!(
            method,
            "LoadGraphicsPipeline" | "LoadComputePipeline" | "LoadPipeline"
        )
    }

    /// The archive belongs to the device, so look up its name after reclaiming
    /// it. Keep only the validation key across the job. The dispatcher checks
    /// the library again, including whether another thread finished it first.
    pub(in crate::win::d3d12) fn load_job12(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &Image,
    ) -> Option<Job> {
        if !enabled()
            || !crate::trial::on(crate::trial::LIBRARY_JOBS)
            || self.dxgi.drafts.ready.contains_key(&img.tid)
            || cpu.gpr[2] == 0
        {
            return None;
        }
        let Library(lib) = &self.gpu12.roots.objects.get(&cpu.gpr[1])?.contents else {
            return None;
        };
        let name = string(img, cpu.gpr[2], true).ok()?;
        let key = lib.pending(&name)?;
        self.draft12(method, img, cpu.gpr[8], cpu.gpr[9], Some(key))
    }

    fn draft12(
        &mut self,
        method: &str,
        img: &Image,
        ptr: u64,
        id: u64,
        expected: Option<Key>,
    ) -> Option<Job> {
        let drafts = &mut self.dxgi.drafts;
        let kit = &self.gpu12.kit;
        if !enabled()
            || drafts.ready.contains_key(&img.tid)
            || kit.raw.0.is_null()
            || [ptr, id].contains(&0)
            || !matches!(iid(img, id), Ok(id) if Contents::is_pipeline(id))
        {
            return None;
        }
        let request = Request::read(img, method, ptr).ok()?;
        let named = match request.signature() {
            0 => None,
            ptr => Some(kit.signatures.get(&ptr)?.clone()),
        };
        let mut copied = drafts.copied();
        copied.read(img, &request)?;
        let (raw, gate, tid) = (kit.raw, Arc::clone(&kit.gate), img.tid);
        let caps = kit.caps.clone();
        Some(Job::apart(move || {
            let Constants(raw) = { raw };
            let signature =
                named.map_or_else(|| embedded(&copied, &request.desc, request.compute), Ok);
            let answer = signature.ok().map(|signature| {
                Answer::find(
                    &Recipe {
                        request: &request,
                        rest: &copied,
                        signature: &signature,
                        raw,
                        caps: &caps,
                    },
                    expected,
                )
            });
            let answer = answer.filter(|_| !copied.missed.get()).map(|mut answer| {
                if let Some(Ok(draft)) = &mut answer.draft {
                    draft.prepare(raw, &gate);
                }
                answer
            });
            move |sys: &mut System| {
                sys.dxgi.drafts.put(tid, request, answer, copied.data);
                Ok(())
            }
        }))
    }

    pub(super) fn create_pso12(
        &mut self,
        img: &mut Image,
        method: &str,
        ptr: u64,
        id: u64,
        out: u64,
        expected: Option<(Key, Option<Pso>)>,
    ) -> Result<u64> {
        if out != 0 {
            img.put64(out, 0)?;
        }
        if ptr == 0 || id == 0 {
            return Ok(ARG);
        }
        if !Contents::is_pipeline(iid(img, id)?) {
            return Ok(NO_INTERFACE);
        }
        let reject = |reason: &str| {
            imports::note(&format!("{method} rejected: {reason}"));
            Ok(ARG)
        };
        let request = match Request::read(img, method, ptr) {
            Ok(request) => request,
            Err(Fault::Memory(reason)) => return Err(reason),
            Err(Fault::Size) => return Ok(ARG),
            Err(Fault::Stream) => return reject("unsupported stream"),
        };
        let answer = self.dxgi.drafts.take(img.tid, &request);
        let g = &mut self.gpu12;
        let signature = match request.signature() {
            // An answer already took it into account.
            0 if answer.is_none() => embedded(img, &request.desc, request.compute),
            ptr => Ok(g.roots.named(ptr)),
        };
        let signature = match signature {
            Ok(signature) => signature,
            Err(reason) => return reject(&reason),
        };
        let recipe = Recipe {
            request: &request,
            rest: img,
            signature: &signature,
            raw: g.raw,
            caps: &g.capabilities,
        };
        let Answer { key, draft } = answer.unwrap_or_else(|| Answer {
            key: recipe.key(),
            draft: None,
        });
        let key = match key {
            Ok(key) => key,
            Err(reason) => return reject(&reason),
        };
        if let Some(status) = request.mismatch(img, &key)? {
            return Ok(status);
        }
        if let Some((required, live)) = expected {
            if required != key {
                return Ok(ARG);
            }
            if let Some(pso) = live {
                if out == 0 {
                    return Ok(1);
                }
                self.root_object(img, Pipeline((pso, key)), out)?;
                return Ok(0);
            }
        }
        let draft = draft.unwrap_or_else(|| recipe.draft());
        let built = draft.and_then(|mut draft| draft.build(g.raw).map(|_| draft));
        let draft = match built {
            Ok(draft) => draft,
            Err(reason) => return reject(&reason),
        };
        if out == 0 {
            return Ok(1);
        }
        let Some(pso) = g.pipeline.keep(draft) else {
            return Ok(0x8007000e);
        };
        self.root_object(img, Pipeline((pso, key)), out)?;
        Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(img: &mut Image, at: u64, words: &[u64]) {
        for (i, word) in words.iter().enumerate() {
            img.put64(at + i as u64 * 8, *word).unwrap();
        }
    }

    /// A graphics pipeline with two shaders and one input element, and its blob.
    fn describe(img: &mut Image) -> u64 {
        let at = img.stack - 2048;
        let [vs, ps, element, name, blob] = [1024, 1152, 1280, 1344, 1408].map(|n| at + n);
        write(img, at, &[0; 256]);
        write(img, at, &[77, vs, 21, ps, 64]);
        write(img, at + 552, &[element, 1]);
        write(img, at + 632, &[blob, 32]);
        write(img, vs, &[1, 2, 3]);
        write(img, ps, &[4; 8]);
        write(img, element, &[name, 28 << 32, 0, 0]);
        write(img, name, &[u64::from_le_bytes(*b"POSITION"), 0]);
        write(img, blob, &[9; 4]);
        at
    }

    fn signature() -> Named {
        let layout = Layout::from_words(vec![1, 0, 24, 0, 0, 1]).unwrap();
        Named(Some(Arc::new(layout)))
    }

    #[test]
    fn a_copy_has_all_that_a_pipeline_depends_on() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let at = describe(&mut img);
        let read = |img: &Image| Request::read(img, "CreateGraphicsPipelineState", at).ok();
        let request = read(&img).unwrap();
        assert_eq!((request.signature(), request.blob.1), (77, 32));
        let mut copied = Copied::default();
        copied.read(&img, &request).unwrap();
        let (signature, caps) = (signature(), features::Caps::default());
        let recipe = |rest: &dyn Guest| {
            let recipe = Recipe {
                request: &request,
                rest,
                signature: &signature,
                raw: std::ptr::null_mut(),
                caps: &caps,
            };
            let key = recipe.key().unwrap();
            assert_eq!(request.mismatch(rest, &key), Ok(Some(ARG)));
            assert_eq!(
                request.mismatch(
                    rest,
                    &[9, 0, 0, 0, 0, 0, 0, 0].repeat(4).try_into().unwrap()
                ),
                Ok(None)
            );
            assert_eq!(recipe.read64(DESC + 16), Ok(21));
            assert!(recipe.bytes(DESC + 640, 32).is_err());
            key
        };
        let key = recipe(&img);
        // The program can reuse its memory once it has the pipeline.
        write(&mut img, at, &[u64::MAX; 256]);
        assert_eq!(recipe(&copied), key);
        assert!(!copied.missed.get());
    }

    #[test]
    fn a_library_mismatch_stops_before_shader_translation() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let at = describe(&mut img);
        write(&mut img, at + 632, &[0, 0]);
        let request = Request::read(&img, "LoadGraphicsPipeline", at)
            .ok()
            .unwrap();
        let recipe = Recipe {
            request: &request,
            rest: &img,
            signature: &signature(),
            raw: std::ptr::null_mut(),
            caps: &features::Caps::default(),
        };
        let key = recipe.key().unwrap();
        let mut wrong = key;
        wrong[0] ^= 1;
        let answer = Answer::find(&recipe, Some(wrong));
        assert_eq!(answer.key, Ok(key));
        assert!(answer.draft.is_none());
        // The matching entry reaches the deliberately invalid shaders.
        assert!(matches!(
            Answer::find(&recipe, Some(key)).draft,
            Some(Err(_))
        ));
    }

    #[test]
    fn a_blob_of_another_size_is_not_ours() {
        let img = crate::tests::vm(&[0xc3]).image;
        for (size, expected) in [(0, None), (31, Some(MISMATCH)), (33, Some(MISMATCH))] {
            let request = Request {
                compute: true,
                desc: [0; DESC_BYTES],
                blob: (0, size),
            };
            assert_eq!(request.mismatch(&img, &[0; 32]), Ok(expected));
        }
    }

    #[test]
    fn the_shaders_bring_a_signature_that_the_program_leaves_out() {
        let container = |tag: &[u8; 4], words: &[u32]| {
            let size = 4 * words.len() as u32;
            let head = [1, 44 + size, 1, 36, u32::from_le_bytes(*tag), size];
            let mut bytes = b"DXBC".to_vec();
            bytes.resize(20, 0);
            bytes.extend((head.iter().chain(words)).flat_map(|word| word.to_le_bytes()));
            let hash = layout::checksum(&bytes[20..]);
            bytes[4..20].copy_from_slice(&hash);
            bytes
        };
        let signed = |flags| container(b"RTS0", &[1, 0, 24, 0, 0, flags]);
        let plain = container(b"DXIL", &[0; 4]);
        let find = |vs: &[u8], ps: &[u8]| {
            let mut copied = Copied::default();
            let mut desc = [0; DESC_BYTES];
            for (at, shader) in [(8, vs), (24, ps)] {
                let address = 0x1000 * at as u64;
                let start = copied.data.len();
                copied.data.extend_from_slice(shader);
                copied.spans.push((address, start..copied.data.len()));
                desc[at..at + 8].copy_from_slice(&address.to_le_bytes());
                desc[at + 8..at + 16].copy_from_slice(&(shader.len() as u64).to_le_bytes());
            }
            embedded(&copied, &desc, false).map(|named| named.0.map(|layout| layout.words[5]))
        };
        assert_eq!(find(&signed(1), &plain), Ok(Some(1)));
        assert_eq!(find(&plain, &signed(1)), Ok(Some(1)));
        assert_eq!(find(&signed(1), &signed(1)), Ok(Some(1)));
        assert_eq!(find(&plain, &plain), Ok(None));
        assert!(find(&signed(1), &signed(0)).is_err());
    }

    #[test]
    fn a_copy_says_when_it_lacks_something() {
        let copied = Copied {
            data: (0..10).collect(),
            spans: vec![(100, 0..4), (200, 4..10)],
            ..Default::default()
        };
        assert_eq!(copied.bytes(101, 3), Ok(&[1, 2, 3][..]));
        assert_eq!(copied.bytes(200, 6), Ok(&[4, 5, 6, 7, 8, 9][..]));
        assert!(!copied.missed.get());
        for (at, len) in [
            (99, 1),
            (102, 3),
            (206, 1),
            (u64::MAX, 1),
            (201, usize::MAX),
        ] {
            copied.missed.set(false);
            assert!(copied.bytes(at, len).is_err());
            assert!(copied.missed.get());
        }
    }

    #[test]
    fn what_makes_no_sense_is_left_to_the_dispatcher() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let at = describe(&mut img);
        // A shader that is too large, one that nobody can read, a blob and elements.
        for (field, value) in [
            (16, LARGEST_SHADER + 1),
            (8, 8),
            (632, 8),
            (560, 33),
            (552, 8),
        ] {
            let old = img.read64(at + field).unwrap();
            img.put64(at + field, value).unwrap();
            let request = Request::read(&img, "CreateGraphicsPipelineState", at).ok();
            assert_eq!(Copied::default().read(&img, &request.unwrap()), None);
            img.put64(at + field, old).unwrap();
        }
        let request = Request::read(&img, "CreateGraphicsPipelineState", at).ok();
        assert_eq!(Copied::default().read(&img, &request.unwrap()), Some(()));
    }

    #[test]
    fn an_answer_serves_the_next_call_of_its_thread_only() {
        let request = |byte| Request {
            compute: true,
            desc: [byte; DESC_BYTES],
            blob: (0, 0),
        };
        let answer = || {
            Some(Answer {
                key: Ok([5; 32]),
                draft: None,
            })
        };
        let mut drafts = Drafts::default();
        drafts.put(1, request(1), answer(), vec![0; 64]);
        // The next copy takes the memory of the last one.
        assert!(drafts.copied().data.capacity() >= 64 && drafts.spare.is_empty());
        assert!(drafts.take(2, &request(1)).is_none());
        assert!(
            drafts
                .take(1, &request(1))
                .is_some_and(|a| a.key == Ok([5; 32]))
        );
        assert!(drafts.take(1, &request(1)).is_none());
        // Another request ends it, and so does one that nobody could answer.
        drafts.put(1, request(1), answer(), Vec::new());
        assert!(drafts.take(1, &request(2)).is_none());
        assert!(drafts.take(1, &request(1)).is_none());
        drafts.put(1, request(1), None, Vec::new());
        assert!(drafts.take(1, &request(1)).is_none());
        assert!(drafts.ready.is_empty());
    }
}
