//! Reuse a checked critical-section address only within a solo flight.
//! A change of ownership, recursion or a different lock calls F again.
use super::{Call, Code, Context, Cpu, FAST, jit, offset_of};

const SECTION: usize = offset_of!(Cpu, jit) + offset_of!(jit::Flight, section);

impl Code<'_> {
    pub(super) fn section(&mut self, call: Call, release: bool) {
        if !std::arch::is_aarch64_feature_detected!("lse") {
            self.invoke(call);
            return;
        }
        let cold = self.misses.len();
        self.load(2, SECTION);
        self.miss(0xb4000002); // cbz x2,handler
        self.words.push(0xca090042); // eor x2,x2,x9
        self.miss(0xb5000002);
        self.words.extend([
            0x8b090363, // add x3,x27,x9
            0x91004063, // add x3,x3,#16 (owner)
            0xb9400385 | (((FAST + offset_of!(Context, tid)) as u32 / 4) << 10),
        ]);
        if release {
            self.words.extend([
                0xf9400064, // ldr x4,[x3]
                0xca050084, // eor x4,x4,x5
            ]);
            self.miss(0xb5000004);
            self.words.extend([
                0xf85f8064, // ldur x4,[x3,#-8]
                0xd360fc84, // lsr x4,x4,#32
                0xd1000484, // sub x4,x4,#1
            ]);
            self.miss(0xb5000004);
            self.words.extend([
                0x12800004, // mov w4,#-1
                0xf81f8064, // stur x4,[x3,#-8]
                0xc89ffc7f, // stlr xzr,[x3]
            ]);
        } else {
            self.words.extend([
                0xaa1f03e4, // mov x4,xzr
                0xc8e47c65, // casa x4,x5,[x3]
            ]);
            self.miss(0xb5000004);
            self.words.extend([
                0xd2c00024, // mov x4,#1<<32
                0xf81f8064, // stur x4,[x3,#-8]
            ]);
        }
        self.words.push(0xd2800028); // mov x8,#1
        self.fallback(cold, call);
    }
}
