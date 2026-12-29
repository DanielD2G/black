//! The static walk already schedules every successor. Emit straight-line
//! blocks once instead of optimizing the same suffix at each predecessor.
//! Loop headers, thunks and indirect jumps retain full trace selection.
use super::Translation;
use crate::jit2::{Emit, ExitKind, Flow, M, service, stats, unbounded};
use crate::wow::Decoder;
use iced_x86::DecoderOptions;
use std::time::Instant;

pub(super) fn linear(ip: u64, bytes: &[u8]) -> Option<Translation> {
    let clock = stats::enabled().then(Instant::now);
    let mut decoder = Decoder::with_ip(
        64,
        &bytes[..bytes.len().min(1024)],
        ip,
        DecoderOptions::NONE,
    );
    let mut e = Emit {
        words: Vec::with_capacity(24),
        startup: true,
        unbounded: unbounded(),
        ..Emit::default()
    };
    for n in 1..=128 {
        let i = decoder.decode();
        if i.is_invalid()
            || i.is_string_instruction()
            || i.mnemonic() == M::Pause
            || (iced_x86::Code::Fadd_m32fp..=iced_x86::Code::Fcomip_st0_sti).contains(&i.code())
        {
            return None;
        }
        let flow = i.flow_control();
        let terminal = service::terminal(&i);
        if !terminal && flow != Flow::Next {
            match flow {
                Flow::ConditionalBranch
                    if i.is_jcc_short_or_near() && i.near_branch_target() > i.ip() => {}
                Flow::Call | Flow::IndirectCall | Flow::Return => (),
                _ => return None,
            }
        }
        let end = terminal || flow != Flow::Next;
        if end {
            stats::count(&mut e, n);
        }
        if !e.select(&i, i.rflags_modified(), false) {
            return None;
        }
        #[cfg(test)]
        if flow == Flow::Next {
            e.steps(1);
        }
        e.count = n;
        if end {
            if !terminal && flow == Flow::ConditionalBranch {
                e.exit(ExitKind::Direct(i.next_ip()), None);
            }
            let size = decoder.position();
            if let Some(start) = clock {
                stats::compiled(&e, start.elapsed(), size);
            }
            return Some(Translation {
                source: vec![(ip, bytes[..size].to_vec())],
                emit: Some(e),
            });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_branches_record_both_successors_without_copying_the_tail() {
        let ip = 0x140001000;
        let bytes = [0x31, 0xc0, 0x74, 1, 0x90, 0xc3];
        let t = linear(ip, &bytes).unwrap();
        assert_eq!(t.source, [(ip, bytes[..4].to_vec())]);
        let e = t.emit.unwrap();
        assert!(e.startup);
        assert_eq!(e.count, 2);
        assert_eq!(e.exits.len(), 2);
        assert_eq!(e.exits[0].kind, ExitKind::Direct(ip + 5));
        assert_eq!(e.exits[1].kind, ExitKind::Direct(ip + 4));
        assert!(linear(ip, &[0xff, 0xc9, 0x75, 0xfc]).is_none());
        assert!(linear(ip, &[0xff, 0xe0]).is_none());
        assert!(linear(ip, &[0xeb, 0x01, 0x90, 0xc3]).is_none());
        assert!(linear(ip, &[0x31, 0xc0, 0x0f]).is_none());
    }

    #[test]
    fn cold_flags_and_memory_match_fresh_code_on_each_arm() {
        use crate::jit2::{compile, flow};
        let ip = 0x140001000;
        // mov [rdi],ecx; add eax,ecx; jnz target
        let bytes = [0x89, 0x0f, 0x01, 0xc8, 0x75, 1];
        let e = linear(ip, &bytes).unwrap().emit.unwrap();
        let reference = compile(ip, |p| (p == ip).then(|| bytes.to_vec()), |_, _| false).unwrap();
        let cold = flow::publish_once(&e);
        let hot = flow::publish_once(&reference);
        for a in [0, 1, u32::MAX, i32::MAX as u32, 0x80000000] {
            for b in [0, 1, u32::MAX, 0x80000000] {
                let mut x = crate::native::Cpu::default();
                x.gpr[0] = a as u64;
                x.gpr[1] = b as u64;
                let mut y = x.clone();
                let mut dst = [0u8; 8];
                let mut other = dst;
                let u = unsafe { cold.run(&mut x, dst.as_mut_ptr()) };
                let v = unsafe { hot.run(&mut y, other.as_mut_ptr()) };
                assert_eq!(u, v);
                assert_eq!(x, y);
                assert_eq!(dst, other);
            }
        }
    }
}
