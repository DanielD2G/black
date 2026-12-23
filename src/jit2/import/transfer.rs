//! Inline a constant transfer only when each operand fits one accessible
//! guest page. Larger and crossing transfers use the regular import path.
use super::{Code, Context, FAST, jit, offset_of};

impl Code<'_> {
    fn span(&mut self, addr: u32, n: u32, write: bool) {
        // x2 = pinned permissions, x3 = arena length - 1. BIC also rejects
        // noncanonical guest addresses without modifying the guest NZCV.
        self.words.push(0x8a230004 | (addr << 5)); // bic x4,addr,x3
        self.miss(0xb5000004);
        if n > 1 {
            self.words.extend([
                0x91000004 | ((n - 1) << 10) | (addr << 5), // add x4,addr,#n-1
                0xca040004 | (addr << 5),                   // eor x4,addr,x4
                0xd34cfc84,                                 // lsr x4,x4,#12
            ]);
            self.miss(0xb5000004);
        }
        self.words.extend([
            0xd34cfc04 | (addr << 5), // lsr x4,addr,#12
            0x38646844,               // ldrb w4,[x2,x4]
        ]);
        if !write {
            self.words.push(0x53017c84); // lsr w4,w4,#1 (prot > 1)
            self.miss(0x34000004);
            return;
        }
        self.words.push(0x51001084); // sub w4,w4,#4 (PAGE_READWRITE)
        self.miss(0x35000004);
        let shift = crate::pe::arena::page_size().trailing_zeros();
        self.load(4, FAST + jit::ARMED);
        self.words.extend([
            0xd340fc05 | (shift << 16) | (addr << 5), // lsr x5,addr,#host_shift
            0xd346fca6,                               // lsr x6,x5,#6
            0x8b060c84,                               // add x4,x4,x6,lsl #3
            0xc8dffc84,                               // ldar x4,[x4]
            0x9ac52484,                               // lsr x4,x4,x5
        ]);
        self.miss(0x37000004); // tbnz w4,#0,normal
    }

    pub(super) fn transfer(&mut self, fill: bool, n: u32) {
        self.words.push(0xd1000262 | n << 10); // sub x2,x19,#n
        self.miss(0xb5000002);
        if n != 0 {
            self.load(2, FAST + jit::PERMISSIONS);
            self.load(3, FAST + offset_of!(Context, len));
            self.words.push(0xd1000463);
            self.span(9, n, true);
            if fill {
                self.words.push(0x4e010d40); // dup v0.16b,w10
            } else {
                self.span(10, n, false);
                self.words.push(0x8b0a0362); // add x2,x27,x10
            }
            self.words.push(0x8b090363); // add x3,x27,x9
            // A final overlapping chunk avoids reading or writing padding.
            // Load everything before the first store, including for memmove.
            let mut chunks = Vec::new();
            let mut pos = 0;
            while pos < n {
                let width = (n - pos).min(16).next_power_of_two().min(16);
                let width = if width > n { width / 2 } else { width };
                let start = pos.min(n - width);
                let op = match width {
                    1 => 0x3c000000,
                    2 => 0x7c000000,
                    4 => 0xbc000000,
                    8 => 0xfc000000,
                    16 => 0x3c800000,
                    _ => unreachable!(),
                };
                chunks.push(op | start << 12 | if fill { 0 } else { chunks.len() as u32 });
                pos += width;
            }
            if !fill {
                for &op in &chunks {
                    self.words.push(op | 0x00400040); // ldur [x2]
                    if crate::tso::order_bulk() {
                        self.words.push(0xd5033bbf);
                    }
                }
            }
            for op in chunks {
                if crate::tso::order_bulk() {
                    self.words.push(0xd5033bbf);
                }
                self.words.push(op | 0x60); // stur [x3]
            }
        }
        self.words.push(0xaa0903e8); // mov x8,x9
    }
}
