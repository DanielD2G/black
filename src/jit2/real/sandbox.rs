//! Bound every operand before either unlinked translation runs. If a register
//! used in a later address was written, return to the harness and check it
//! against the newly compared state. Never dereference an unchecked guest VA.
use crate::{
    native::{Cpu, Dispatch, Pages},
    pe::{Image, arena::Arena},
};
use iced_x86::{
    FlowControl as Flow, Instruction, InstructionInfoFactory, Mnemonic as M, OpAccess, OpKind,
    Register as R,
};
use std::ops::Range;

const SIZE: usize = 16384;
fn image() -> Image {
    Image {
        main_len: SIZE,
        permissions: vec![4; SIZE / 4096],
        readonly_end: 0,
        missed: Default::default(),
        pe_hashes: vec![],
        exports: None,
        windows: vec![].into(),
        mem: Arena::new(SIZE, true).unwrap(),
        base: 0,
        entry: 0,
        tls: vec![],
        gs: 0,
        teb: 0,
        tid: 1,
        tls_template: vec![],
        tls_size: 0,
        version: None,
        stack: 0,
        stack_reserve: 0,
        large_addresses: false,
        imports: Default::default(),
        iat: vec![],
        exec: vec![].into(),
    }
}

pub(super) struct Random(pub u64);
impl Random {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn fill(&mut self, mem: &mut [u8]) {
        for word in mem.as_chunks_mut::<8>().0 {
            let v = self.next();
            // Include pointer-shaped values for linked structures.
            word.copy_from_slice(&if v & 1 == 0 { 1024 + (v & 0x1ff8) } else { v }.to_le_bytes());
        }
    }
}

pub(super) struct Sandbox {
    pub a: Image,
    pub b: Image,
    pub table: Box<Dispatch>,
    pub pages: Pages,
    globals: Vec<Range<usize>>,
}
impl Sandbox {
    pub fn new() -> Self {
        let a = image();
        let mut table = Dispatch::new();
        table.sync(&a);
        Self {
            a,
            b: image(),
            table,
            pages: Pages::new(),
            globals: Vec::new(),
        }
    }
    pub fn reset(&mut self, r: &mut Random) -> Cpu {
        for span in self.globals.drain(..) {
            for image in [&mut self.a, &mut self.b] {
                image.mem.unmap(span.start, span.end);
            }
        }
        r.fill(&mut self.a.mem[..SIZE]);
        self.b.mem[..SIZE].copy_from_slice(&self.a.mem[..SIZE]);
        let mut cpu = Cpu {
            gpr: std::array::from_fn(|_| 1024 + (r.next() & 0x1ff8)),
            ymm: std::array::from_fn(|_| std::array::from_fn(|_| r.next())),
            remaining: 1,
            mxcsr: 0x1f80,
            x87_control: 0x27f,
            gs: 512,
            fs: 256,
            ..Default::default()
        };
        cpu.set_flags(r.next());
        cpu.gpr[4] = 0x3808 + (r.next() & 0x3f0);
        cpu
    }

    // Also allow up to four private pages of randomized RIP-relative data. No
    // executable bytes or pointers into the host are mapped into either VM.
    fn mapped(&mut self, va: usize, n: usize, rip: bool, r: &mut Random) -> bool {
        let Some(end) = va.checked_add(n) else {
            return false;
        };
        if end <= SIZE {
            return true;
        }
        if self.globals.iter().any(|g| g.start <= va && end <= g.end) {
            return true;
        }
        if rip
            && self.globals.len() < 4
            && va >= SIZE
            && end <= self.a.jit_len().min(self.b.jit_len())
        {
            let lo = va & !(SIZE - 1);
            let hi = lo + SIZE;
            if end > hi {
                return false;
            }
            self.a.mem.commit(lo, hi, 4);
            self.b.mem.commit(lo, hi, 4);
            r.fill(&mut self.a.mem[lo..hi]);
            self.b.mem[lo..hi].copy_from_slice(&self.a.mem[lo..hi]);
            self.globals.push(lo..hi);
            return true;
        }
        false
    }

    pub fn difference(&self) -> Option<String> {
        for span in std::iter::once(0..SIZE).chain(self.globals.iter().cloned()) {
            let a = &self.a.mem[span.clone()];
            let b = &self.b.mem[span.clone()];
            if a != b {
                let i = a.iter().zip(b).position(|(x, y)| x != y).unwrap();
                return Some(format!(
                    "mem[{:#x}]={:02x}/{:02x}",
                    span.start + i,
                    a[i],
                    b[i]
                ));
            }
        }
        None
    }

    pub fn check(
        &mut self,
        factory: &mut InstructionInfoFactory,
        i: &Instruction,
        regs: &mut [Option<u64>; 16],
        cpu: &Cpu,
        r: &mut Random,
    ) -> Result<(), &'static str> {
        if i.is_invalid() {
            return Err("decode");
        }
        if crate::jit2::service::terminal(i)
            || i.is_string_instruction()
            || i.has_lock_prefix()
            || i.is_privileged()
            || !matches!(
                i.flow_control(),
                Flow::Next
                    | Flow::ConditionalBranch
                    | Flow::UnconditionalBranch
                    | Flow::Return
                    | Flow::IndirectBranch
                    | Flow::Call
                    | Flow::IndirectCall
            )
            || matches!(
                i.mnemonic(),
                M::Enter
                    | M::Leave
                    | M::Rdrand
                    | M::Rdseed
                    | M::Cpuid
                    | M::Pause
                    | M::Ldmxcsr
                    | M::Vldmxcsr
            )
            || (matches!(i.mnemonic(), M::Bt | M::Btc | M::Btr | M::Bts)
                && i.op0_kind() == OpKind::Memory)
            || (i.mnemonic() == M::Pop && i.op0_kind() == OpKind::Memory)
            || (i.is_stack_instruction()
                && !matches!(i.mnemonic(), M::Push | M::Pop | M::Ret | M::Call))
        {
            return Err("excluded");
        }
        let info = factory.info(i);
        for mem in info.used_memory() {
            let n = mem.memory_size().size();
            if !(1..=32).contains(&n) || mem.vsib_size() != 0 {
                return Err("excluded");
            }
            let va = mem
                .virtual_address(0, |reg, _, _| {
                    if reg.is_segment_register() {
                        Some(cpu.segment_base(reg))
                    } else if reg.is_gpr() {
                        regs[reg.full_register().number()]
                    } else {
                        None
                    }
                })
                .ok_or("split")?;
            if !self.mapped(va as usize, n, i.is_ip_rel_memory_operand(), r) {
                return Err("bounds");
            }
        }
        let rsp = regs[4];
        for reg in info.used_registers() {
            if reg.register().is_gpr()
                && !matches!(
                    reg.access(),
                    OpAccess::Read | OpAccess::CondRead | OpAccess::NoMemAccess
                )
            {
                regs[reg.register().full_register().number()] = None;
            }
        }
        if i.is_stack_instruction() && i.op0_register().full_register() != R::RSP {
            regs[4] = rsp.map(|s| s.wrapping_add_signed(i.stack_pointer_increment() as i64));
        }
        Ok(())
    }
}
