//! A small, unaligned-size allocation still goes through the same allocator.
//! For an exact repeat in a solo flight, reuse its two pinned atomic slots.
//! A different allocation can consume the cache between calls, so observe
//! *both* ownership words before changing either of them.
use super::{Call, Code, Cpu, jit, offset_of};

const HEAP: usize = offset_of!(Cpu, jit) + offset_of!(jit::Flight, heap);

impl Code<'_> {
    pub(super) fn heap(&mut self, call: Call, alloc: bool) {
        let cold = self.misses.len();
        self.words.extend([
            0x91000390 | (HEAP as u32) << 10, // add x16,x28,#heap
            0xa9400e02,                       // ldp x2,x3,[x16]      handle, address
            0xa9411604,                       // ldp x4,x5,[x16,#16]  size, packed metadata
            0xa9421e06,                       // ldp x6,x7,[x16,#32]  cache, live
        ]);
        self.miss(0xb4000006); // cbz x6,handler
        self.words.push(0xca090042); // eor x2,x2,x9
        self.miss(0xb5000002);
        if alloc {
            // Both the actual R8 and the validated writable length must
            // match the unrolled zero fill, even after a size hint miss.
            let size = call.size.unwrap();
            self.words.extend([
                0xd1000262 | (size << 10), // sub x2,x19,#size
                0xd1000084 | (size << 10), // sub x4,x4,#size
                0xaa040042,                // orr x2,x2,x4
            ]);
        } else {
            self.words.push(0xca130062); // eor x2,x3,x19
        }
        self.miss(0xb5000002);
        self.words.extend([
            0xc8dffcc2,                                  // ldar x2,[x6]
            0xc8dffce4,                                  // ldar x4,[x7]
            if alloc { 0xca030042 } else { 0xca050084 }, // cache == address / live == packed
            0xaa040042,                                  // orr x2,x2,x4
        ]);
        self.miss(0xb5000002);
        if alloc {
            self.words.extend([
                0xc89ffcdf, // stlr xzr,[x6]
                0x8b030362, // add x2,x27,x3
            ]);
            for i in 0..call.size.unwrap() / 16 {
                self.words.push(0xa9007c5f | (i << 16)); // stp xzr,xzr,[x2,#16*i]
            }
            self.words.extend([
                0xc89ffce5, // stlr x5,[x7]
                0xaa0303e8, // mov x8,x3
            ]);
        } else {
            self.words.extend([
                0xc89ffcff, // stlr xzr,[x7]
                0xc89ffcc3, // stlr x3,[x6]
                0xd2800028, // mov x8,#1
            ]);
        }
        self.fallback(cold, call);
    }
}
