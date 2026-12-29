use super::*;
use std::sync::LazyLock;

static ENABLED: LazyLock<bool> =
    LazyLock::new(|| std::env::var("BLACK_D3D12_STATS").as_deref() == Ok("1"));

pub(super) struct Timings {
    start: load::frame::Stamp,
    previous: load::frame::Stamp,
    wait: i128,
    upload: i128,
}

impl Timings {
    pub(super) fn start() -> Option<Self> {
        ENABLED.then(|| {
            let start = load::frame::Stamp::now();
            Self {
                start,
                previous: start,
                wait: 0,
                upload: 0,
            }
        })
    }

    fn since(&mut self) -> i128 {
        let now = load::frame::Stamp::now();
        let mut cost = load::frame::Cost::default();
        cost.add(self.previous, now);
        self.previous = now;
        cost.cpu_us()
    }

    pub(super) fn completed(&mut self) {
        self.wait = self.since();
    }

    pub(super) fn uploaded(&mut self) {
        self.upload = self.since();
    }

    pub(super) fn report(mut self, g: &Graphics) {
        let encode = self.since();
        let mut cost = load::frame::Cost::default();
        let elapsed = cost.add(self.start, self.previous).as_micros();
        // This ends before queue submission. Several lists can contribute to one Present.
        eprintln!(
            "compat list12 frame={} commands={} draws={} mapped={} wall_us={elapsed} complete_cpu_us={} upload_cpu_us={} encode_cpu_us={encode}",
            g.swap.frames.wrapping_add(1),
            g.commands.len(),
            g.draw_count(),
            g.uploads.writes.mapped(),
            self.wait,
            self.upload
        );
    }
}

pub(super) fn creation(method: &str) -> Option<load::frame::Stamp> {
    (*ENABLED && (method.starts_with("Create") || method == "Map" || method == "Unmap"))
        .then(load::frame::Stamp::now)
}

pub(super) fn created(g: &Graphics, start: load::frame::Stamp, method: &str, result: &Result<u64>) {
    let mut cost = load::frame::Cost::default();
    let wall = cost.add(start, load::frame::Stamp::now()).as_micros();
    eprintln!(
        "compat create12 frame={} method={method} status={:#x} wall_us={wall} cpu_us={} buffers={} textures={}",
        g.swap.frames.wrapping_add(1),
        result.as_ref().copied().unwrap_or(u64::MAX),
        cost.cpu_us(),
        g.uploads.handles.len(),
        g.surfaces.len()
    );
}

#[cfg(all(test, black_mac_vulkan))]
#[test]
fn a_list_chooses_which_gpu_operations_to_time() {
    use std::ffi::{CStr, c_char};
    unsafe extern "C" {
        fn black_test_gpu_op(list: *const c_char, kind: *const c_char, pso: u32) -> i32;
    }
    let mark = |list: &CStr, kind: &CStr, pso| unsafe {
        black_test_gpu_op(list.as_ptr(), kind.as_ptr(), pso)
    };
    for all in [c"", c"1"] {
        assert_eq!(mark(all, c"dispatch", 7), 2);
        assert_eq!(mark(all, c"copy_image", 7), 2);
    }
    assert_eq!(mark(c"0", c"dispatch", 7), 0);
    assert_eq!(mark(c"compute", c"dispatch", 0x12_abcd), 1);
    assert_eq!(mark(c"compute", c"indirect", 0), 1);
    assert_eq!(mark(c"compute", c"fill", 0x12_abcd), 0);
    assert_eq!(mark(c"compute", c"copy_image", 0), 0);
    let list = c"0012abcd,copies";
    assert_eq!(mark(list, c"dispatch", 0x12_abcd), 1);
    assert_eq!(mark(list, c"indirect", 0x12_abcd), 1);
    assert_eq!(mark(list, c"dispatch", 0x12_abce), 0);
    assert_eq!(mark(list, c"image_buffer", 0), 1);
    // The last PSO has nothing to do with a copy.
    assert_eq!(mark(c"0012abcd", c"fill", 0x12_abcd), 0);
}

#[cfg(all(test, black_mac_vulkan))]
#[test]
fn barriers_between_dispatches_owe_the_rest_to_other_commands() {
    use std::ffi::{CString, c_char};
    unsafe extern "C" {
        fn black_test_barriers12(list: *const c_char, stages: *mut u32) -> u32;
    }
    // C joins compute to compute, W is whole, and a small letter adds the host.
    let barriers = |list: &str| {
        let mut stages = [0; 64];
        let text = CString::new(list).unwrap();
        let count = unsafe { black_test_barriers12(text.as_ptr(), stages.as_mut_ptr()) };
        const ALL: u32 = 0x1_0000;
        let name = |pair: &[u32]| match pair {
            [0x800, 0x800] => 'C',
            [ALL, 0x4000] => 'h',
            [0x1000, 0x800] => 't',
            [src, dst] if src & dst & ALL == 0 => '?',
            [_, dst] if dst & 0x4000 != 0 => 'w',
            _ => 'W',
        };
        let pairs = stages[..2 * count as usize].chunks(2);
        pairs.map(name).collect::<String>()
    };
    // Whatever ran before is unknown, so the first one is whole.
    assert_eq!(barriers("wdwdwd"), "WCC");
    assert_eq!(barriers("dwdwd"), "WC");
    // One that comes with the next command pays the debt, or one of its own.
    assert_eq!(barriers("wdwdwx"), "WCW");
    assert_eq!(barriers("wdwdx"), "WCW");
    assert_eq!(barriers("wdwdn"), "WCW");
    assert_eq!(barriers("wdwde"), "WCW");
    assert_eq!(barriers("wdwddx"), "WCW");
    assert_eq!(barriers("wdx"), "W");
    // After other work the next one is whole again.
    assert_eq!(barriers("wdwdxwdwd"), "WCWWC");
    assert_eq!(barriers("wdewdwd"), "WWC");
    // Images only move with it from shaders to shaders.
    assert_eq!(barriers("wdidx"), "WCW");
    assert_eq!(barriers("wdwdax"), "WCW");
    assert_eq!(barriers("wdad"), "WW");
    // A smaller barrier could count on the whole one that did not happen.
    assert_eq!(barriers("wdtd"), "Wt");
    assert_eq!(barriers("wdwdtd"), "WCW");
    assert_eq!(barriers("wdwdhe"), "WCw");
    assert_eq!(barriers("wdhe"), "Wh");
    // What nobody ended says nothing about the next use of the same buffer.
    assert_eq!(barriers("wrx"), "");
    assert_eq!(barriers("wdirx"), "W");
    assert_eq!(barriers("wdwdrx"), "WC");
    assert_eq!(barriers("wdwdrwdwd"), "WCWC");
}

#[cfg(all(test, black_mac_vulkan))]
#[test]
fn gpu_pass_reports_can_sample_batches_without_dropping_totals() {
    use std::ffi::{CStr, c_char};
    unsafe extern "C" {
        fn black_test_gpu_pass_period(flag: *const c_char) -> u32;
    }
    let period = |flag: &CStr| unsafe { black_test_gpu_pass_period(flag.as_ptr()) };
    assert_eq!(unsafe { black_test_gpu_pass_period(std::ptr::null()) }, 1);
    assert_eq!(period(c"0"), 0);
    assert_eq!(period(c"1"), 1);
    assert_eq!(period(c"53"), 53);
    for invalid in [c"", c"-3", c"4294967296", c"53x"] {
        assert_eq!(period(invalid), 1);
    }
}
