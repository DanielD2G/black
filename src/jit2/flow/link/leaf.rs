//! Inline small register-only functions at watched indirect CALL sites.
//! Compile through the regular selector, leaving all exit flags live.
mod select;
use super::{B, Builder, Emit, Image, branch};
use crate::jit2::{ExitKind, compile_region, ir, memory};
use crate::native::Dispatch;
use iced_x86::{Code, FlowControl};

pub(super) struct Leaves {
    bodies: Vec<Vec<u32>>,
    ret: u64,
}

impl Leaves {
    pub(super) fn prepare(
        image: &Image,
        dispatch: &mut Dispatch,
        e: &Emit,
        targets: &[u64],
        code: &mut Vec<(u64, Vec<u8>)>,
    ) -> Option<Self> {
        let ExitKind::Call { target: None, ret } = e.exits.last()?.kind else {
            return None;
        };
        if crate::tso::mode() != 0 || !e.unbounded || targets.len() > 8 {
            return None;
        }
        let mut bodies = Vec::new();
        let mut spans = Vec::new();
        for &ip in targets {
            let bytes = image.code(ip).ok()?;
            let bytes = &bytes[..bytes.len().min(96)];
            let region = ir::build(ip, |p| (p == ip).then(|| bytes.to_vec()), |_, _| false);
            let (end, ops) = region.nodes.split_last()?;
            if end.inst.code() != Code::Retnq
                || ops.len() > 12
                || ops.iter().any(|n| {
                    n.may_fault
                        || n.inst.flow_control() != FlowControl::Next
                        || n.inst.is_string_instruction()
                        || n.uses.iter().chain(&n.defs).any(|v| {
                            matches!(v.slot, ir::Slot::Mem | ir::Slot::Gpr(4) | ir::Slot::Xmm(_))
                        })
                })
            {
                return None;
            }
            let bytes = bytes.get(..end.inst.next_ip().checked_sub(ip)? as usize)?;
            let mut body = memory::with_bounds((0, 0), || {
                compile_region(
                    ip,
                    |p| (p == ip).then(|| bytes.to_vec()),
                    |_, _| false,
                    false,
                )
            })?;
            let [site] = body.sites.as_slice() else {
                return None;
            };
            if site.ip != end.inst.ip()
                || body.words[site.word] != 0xf86c6b60
                || body.exits.len() != 1
                || body.exits[0].kind != ExitKind::Return
                || body.words.len() > 64
            {
                return None;
            }
            // No instruction between the private return store and this RET
            // can observe RSP, touch memory, fault, or leave the block.
            body.words.truncate(site.word);
            #[cfg(test)]
            memory::with_bounds((0, 0), || body.steps(1));
            bodies.push(body.words);
            spans.push((ip, bytes.to_vec()));
        }
        let ret = if let Some((words, end)) = select::plan(image, ret, &mut spans) {
            bodies = vec![words];
            end
        } else {
            ret
        };
        for (ip, bytes) in &spans {
            if !dispatch.track(image, *ip..*ip + bytes.len() as u64) {
                return None;
            }
        }
        *code = spans;
        Some(Self { bodies, ret })
    }

    pub(super) fn emit(self, b: &mut Builder) {
        // The range guard precedes the pop. On a miss x0 and RSP still
        // describe a completed CALL. On a hit all arms share one return.
        if self.bodies.len() == 1 {
            b.words.extend(self.bodies.into_iter().next().unwrap());
        } else {
            let entries = super::switch::dispatch_table(b, self.bodies.len());
            let mut done = Vec::new();
            for (i, body) in self.bodies.into_iter().enumerate() {
                let slot = entries + i;
                b.words[slot] = branch(B, slot * 4, b.words.len() * 4).unwrap();
                b.words.extend(body);
                done.push(b.words.len());
                b.words.push(B);
            }
            b.words.pop();
            done.pop();
            let join = b.words.len();
            for at in done {
                b.words[at] = branch(B, at * 4, join * 4).unwrap();
            }
        }
        b.words.push(0x9100218c); // add x12,x12,#8
        let word = b.words.len();
        b.words.push(B);
        b.direct(word, self.ret, true);
    }
}
