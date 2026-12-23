use super::{tests::record, *};
use crate::vm::fast::Threads;

const CODE: u32 = 0x1000;
const INFO: u32 = 0x1400;
const FUNCTIONS: u32 = 12;
const SENTINEL: u64 = 0xaaaa_aaaa_aaaa_aaaa;

struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 16
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn pick<T: Copy>(&mut self, from: &[T]) -> T {
        from[self.below(from.len() as u64) as usize]
    }
}

struct Case {
    img: Image,
    sys: System,
    cpu: Cpu,
    threads: Threads,
}

impl Case {
    fn new() -> Self {
        let mut pe = crate::tests::pe(&[0x90; 512]);
        // Readable code, as linkers emit it.
        pe[0x98 + 240 + 39] = 0x60;
        let dir = 0x98 + 112 + 3 * 8;
        pe[dir..dir + 4].copy_from_slice(&0x1300u32.to_le_bytes());
        pe[dir + 4..dir + 8].copy_from_slice(&(12 * FUNCTIONS).to_le_bytes());
        let img = Image::parse(&pe).unwrap();
        let sys = System::new(&img);
        let cpu = Cpu {
            concurrent: 1,
            ..Default::default()
        };
        let mut case = Self {
            img,
            sys,
            cpu,
            threads: Threads::default(),
        };
        for i in 0..FUNCTIONS {
            let start = CODE + 32 * i;
            let at = 0x1300 + 12 * i as usize;
            record(&mut case.img.mem[at..], start, start + 32, INFO + 64 * i);
        }
        case
    }

    fn info(&mut self, function: u32, bytes: &[u8]) {
        let at = (INFO + 64 * function) as usize;
        self.img.mem[at..at + bytes.len()].copy_from_slice(bytes);
    }

    // What a program does to edit its own code: every step is a new layout.
    fn publish(&mut self) {
        let page = self.img.base + 0x1000;
        self.img.protect_pages(page, page + 4096, 0x20);
        self.img.sync_memory();
    }

    fn call(&mut self, args: [u64; 4], sp: u64) {
        for (reg, value) in [1, 2, 8, 9].into_iter().zip(args) {
            self.cpu.gpr[reg] = value;
        }
        self.cpu.gpr[4] = sp;
    }

    fn native(&mut self) -> Option<u64> {
        self.threads
            .prepare(&mut self.cpu, &mut self.sys, &mut self.img);
        let handler = crate::vm::fast::resolve("ntdll.dll!RtlCaptureStackBackTrace").unwrap();
        let before = self.cpu.clone();
        let done = handler(&mut self.cpu) == 0;
        assert!(done || self.cpu == before);
        done.then(|| std::mem::replace(&mut self.cpu.gpr[0], before.gpr[0]))
    }

    fn dispatched(&mut self) -> u64 {
        let pc = self.img.read64(self.cpu.gpr[4]).unwrap();
        self.sys.capture_stack(&self.cpu, &mut self.img, pc)
    }

    fn output(&mut self, clear: bool) -> Vec<u64> {
        let out = self.cpu.gpr[8] - 16;
        let words: Vec<_> = (0..40)
            .map(|i| self.img.read64(out + 8 * i).unwrap())
            .collect();
        if clear {
            for i in 0..40 {
                self.img.put64(out + 8 * i, SENTINEL).unwrap();
            }
        }
        words
    }

    // Returns how often the first and second native attempts succeeded.
    fn compare(&mut self) -> [bool; 2] {
        self.output(true);
        let first = self.native();
        let first_words = self.output(true);
        let expected = self.dispatched();
        let words = self.output(true);
        let second = self.native();
        let second_words = self.output(true);
        for (result, found) in [(first, first_words), (second, second_words)] {
            if let Some(result) = result {
                assert_eq!((result, found), (expected, words.clone()));
            } else {
                assert!(found.iter().all(|&w| w == SENTINEL));
            }
        }
        [first.is_some(), second.is_some()]
    }
}

fn random_info(r: &mut Random) -> Vec<u8> {
    let frame = r.pick(&[0u8, 0, 0, 0, 0, 0, 0, 5, 0x15, 3, 0x23, 0, 0, 0, 0, 4]);
    let prolog = r.below(24) as u8;
    let mut codes = vec![];
    let mut at = prolog;
    for _ in 0..r.below(6) {
        let register = r.pick(&[3u8, 5, 6, 7, 12, 14, 5, 4]);
        let register = if register == 4 && r.below(8) != 0 {
            3
        } else {
            register
        };
        match r.below(24) {
            0..6 => codes.extend([at, register << 4]),
            6..11 => codes.extend([at, (r.below(6) as u8) << 4 | 2]),
            11..13 => codes.extend([at, 1, r.below(12) as u8, 0]),
            13 => codes.extend([at, 0x11, 8 * r.below(4) as u8, 0, 0, 0]),
            14..17 if frame != 0 => codes.extend([at, 3]),
            17..21 => codes.extend([at, register << 4 | 4, r.below(16) as u8, 0]),
            21 => codes.extend([at, register << 4 | 5, 8 * r.below(9) as u8, 0, 0, 0]),
            22 => codes.extend([at, 0x68, r.below(8) as u8, 0]),
            _ if r.below(12) == 0 => codes.extend([at, r.next() as u8]),
            _ => (),
        }
        at = at.saturating_sub(r.below(6) as u8);
    }
    let chain = r.below(10) == 0;
    let version = if r.below(40) == 0 {
        r.next() as u8 & 7
    } else {
        1
    };
    let flags = if chain { 4 } else { r.pick(&[0u8, 0, 1, 3]) };
    let mut info = vec![version | flags << 3, prolog, (codes.len() / 2) as u8, frame];
    info.extend(&codes);
    if !(codes.len() / 2).is_multiple_of(2) {
        info.extend([0; 2]);
    }
    if chain {
        let start = CODE + 32 * r.below(FUNCTIONS.into()) as u32;
        let next = INFO + 64 * r.below(FUNCTIONS.into()) as u32;
        let mut parent = [0; 12];
        record(&mut parent, start, start + 32, next);
        info.extend(parent);
    }
    info.resize(64, 0);
    info
}

#[test]
fn native_captures_match_the_dispatcher_for_random_records_and_stacks() {
    let mut case = Case::new();
    let mut r = Random(0x1234_5678_9abc_def1);
    let mut done = [0; 2];
    let mut frames = 0;
    for round in 0..1200 {
        for i in 0..FUNCTIONS {
            let info = random_info(&mut r);
            case.info(i, &info);
        }
        case.publish();
        let sp = case.img.stack - 4096;
        let top = case.img.read64(case.img.teb + 8).unwrap();
        for _ in 0..24 {
            // Mostly return addresses, so that walks go on for a while.
            for at in (sp..top.min(sp + 3072)).step_by(8) {
                let value = match r.below(80) {
                    0..4 => 0,
                    4..6 => crate::pe::RETURN,
                    6 => r.next(),
                    7..11 => sp + 8 * r.below(380),
                    _ => case.img.base + u64::from(CODE) + r.below(32 * u64::from(FUNCTIONS)),
                };
                case.img.put64(at, value).unwrap();
            }
            for reg in [3, 5, 6, 7, 12, 13, 14, 15] {
                case.cpu.gpr[reg] = sp + 8 * r.below(380);
            }
            let out = sp - 1024;
            let hash = if r.below(2) == 0 { 0 } else { out + 8 * 37 };
            let high = r.next() << 32;
            case.call([high | r.below(3), high | r.below(33), out, hash], sp);
            let [first, second] = case.compare();
            done[0] += usize::from(first);
            done[1] += usize::from(second);
            frames += usize::from(second) * case.dispatched() as usize;
        }
        assert!(round != 0 || !case.sys.unwind_plans(&case.img).is_empty());
    }
    // The records are hostile on purpose. Enough walks must still be native.
    assert!(done[0] > 1000 && done[1] > 5000, "{done:?}");
    assert!(frames > done[1], "{frames} {done:?}");
}

#[test]
fn a_plan_lasts_until_the_module_changes() {
    let mut case = Case::new();
    // sub rsp, 24
    case.info(0, &[1, 4, 1, 0, 4, 0x22, 0, 0]);
    case.publish();
    let sp = case.img.stack - 2048;
    let pc = case.img.entry + 8;
    for at in 0..64 {
        case.img.put64(sp + 8 * at, 0).unwrap();
    }
    for at in [0, 32, 64] {
        case.img.put64(sp + at, pc).unwrap();
    }
    case.call([0, 8, sp - 1024, 0], sp);
    assert_eq!(case.compare(), [false, true]);
    assert_eq!(case.dispatched(), 3);
    // Changing the stack or other data keeps it.
    let data = case.img.stack & !4095;
    case.img.protect_pages(data - 65536, data - 61440, 4);
    assert_eq!(case.compare(), [true, true]);
    // sub rsp, 56
    let page = case.img.base + 0x1000;
    case.img.protect_pages(page, page + 4096, 0x40);
    case.info(0, &[1, 4, 1, 0, 4, 0x62, 0, 0]);
    assert_eq!(
        case.compare(),
        [false, false],
        "writable records can change"
    );
    case.publish();
    assert_eq!(case.compare(), [false, true]);
    assert_eq!(case.dispatched(), 2);
    // Code that lost its execute permission ends the walk again.
    case.img.exec = vec![].into();
    case.img.protect_pages(page, page + 4096, 2);
    assert_eq!(case.compare(), [false, false]);
    assert_eq!(case.dispatched(), 0);
}

#[test]
fn native_captures_reject_what_they_cannot_check() {
    let mut case = Case::new();
    case.info(0, &[1, 0, 0, 0]);
    case.publish();
    let sp = case.img.stack - 2048;
    let pc = case.img.entry + 8;
    let out = sp - 1024;
    for at in 0..256 {
        case.img.put64(sp + 8 * at, pc).unwrap();
    }
    case.call([0, 8, out, out + 256], sp);
    assert_eq!(case.compare(), [false, true]);
    let max = u64::from(u32::MAX);
    for (args, sp) in [
        ([0, 0, out, 0], sp),
        ([0, max, out, 0], sp),
        ([max, 1, out, 0], sp),
        ([0, 8, 0, 0], sp),
        ([0, 8, out, 4], sp),
        ([0, 8, case.img.entry, 0], sp),
        ([0, 8, out, 0], sp + 4),
        ([0, 8, out, 0], case.img.read64(case.img.teb + 8).unwrap()),
        ([0, 8, out, 0], u64::MAX - 7),
    ] {
        case.call(args, sp);
        assert_eq!(case.native(), None, "{args:x?} {sp:x}");
    }
    // The end of the stack is only known to the dispatcher.
    let top = case.img.read64(case.img.teb + 8).unwrap();
    for at in (top - 64..top).step_by(8) {
        case.img.put64(at, pc).unwrap();
    }
    case.call([0, 32, out, 0], top - 64);
    assert_eq!(case.compare(), [false, false]);
    assert_eq!(case.dispatched(), 8);
}

#[test]
fn plans_survive_growth_and_concurrent_readers() {
    let mut case = Case::new();
    case.info(0, &[1, 4, 1, 0, 4, 0x22, 0, 0]);
    case.publish();
    let sp = case.img.stack - 2048;
    let pc = case.img.entry + 8;
    for at in 0..64 {
        case.img.put64(sp + 8 * at, 0).unwrap();
    }
    for at in [0, 32, 64] {
        case.img.put64(sp + at, pc).unwrap();
    }
    case.call([0, 8, sp - 1024, 0], sp);
    assert_eq!(case.compare(), [false, true]);
    let old = case.sys.unwind_plans(&case.img).clone();
    std::thread::scope(|s| {
        for _ in 0..3 {
            let old = old.clone();
            let entry = case.img.entry;
            s.spawn(move || {
                for i in 0..200_000 {
                    assert!(old.knows(pc));
                    old.knows(entry + i % 512);
                }
            });
        }
        for i in 0..512 {
            let pc = case.img.entry + i;
            let function = case.sys.lookup_function(&case.img, pc);
            case.sys.learn_frame(&case.img, pc, function);
        }
    });
    assert!(case.sys.unwind_plans(&case.img).knows(pc));
    assert!(old.knows(pc));
    assert_eq!(case.compare(), [true, true]);
}
