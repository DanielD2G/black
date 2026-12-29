//! Private writable code that cannot be watched. As in tier one, finish at
//! the first store, compare the bytes at every entry and never link. This
//! includes return predictions and the indirect thread table.
use super::{Cpu, Emit, ExitKind, LEAVE, Pages, Publication, Result, branch, immediate, memory};
use crate::pe::Image;
use std::mem::offset_of;

pub(super) struct Block {
    _sites: memory::Registration,
    code: Publication,
    source: Vec<(u64, Vec<u8>)>,
}

impl Block {
    pub fn valid(&self, image: &Image) -> bool {
        self.source
            .iter()
            .all(|(p, bytes)| image.code(*p).is_ok_and(|s| s.starts_with(bytes)))
    }
    pub fn pc(&self) -> usize {
        self.code.address(0)
    }
    pub fn publish(
        pages: &mut Pages,
        ip: u64,
        e: Emit,
        source: Vec<(u64, Vec<u8>)>,
    ) -> Result<Self> {
        let mut words = vec![
            0xb9400381 | ((offset_of!(Cpu, interrupt) / 4) as u32) << 10,
            0x35000001, // cbnz w1,stop
            0xb400001e, // cbz x30,stop
            0xd10007de,
        ]; // sub x30,x30,1
        crate::jit2::import::ensure_vectors(&mut words, &e);
        let body = words.len();
        words.extend(&e.words);
        let leave = words.len();
        words.extend(LEAVE);
        let stop = words.len();
        words[1] |= ((stop - 1) as u32) << 5;
        words[2] |= ((stop - 2) as u32) << 5;
        immediate(&mut words, 0, ip);
        words.push(branch(0x14000000, words.len() * 4, leave * 4).unwrap());
        for exit in &e.exits {
            let dest = match exit.kind {
                ExitKind::Direct(to)
                | ExitKind::Call {
                    target: Some(to), ..
                }
                | ExitKind::Bail(to) => {
                    let start = words.len();
                    if matches!(exit.kind, ExitKind::Bail(_)) {
                        words.extend([
                            0x910007de,
                            0xf94003f0,
                            0xd2800001 | ((exit.completed + 1) as u32) << 5,
                            0xf9000201 | super::link::BAIL,
                        ]);
                    }
                    immediate(&mut words, 0, to);
                    words.push(branch(0x14000000, words.len() * 4, leave * 4).unwrap());
                    start
                }
                _ => leave,
            };
            let word = body + exit.word;
            words[word] =
                branch(words[word], word * 4, dest * 4).ok_or("mixed page branch out of range")?;
        }
        crate::jit2::physical::remap(&mut words);
        super::continuation(&mut words, body, &e);
        let code = pages.publish(&words)?;
        let sites = crate::native::faults::register_region(
            code.address(body),
            code.address(leave),
            code.address(0)..code.address(0) + words.len() * 4,
            ip,
            &e.sites,
            &e.held,
        );
        Ok(Self {
            code,
            source,
            _sites: sites,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::Flow;

    #[test]
    fn each_unwatched_store_redecodes_its_successor() {
        // mov byte [rip+1],42 / mov eax,1 / ret
        let mut v = crate::tests::vm(&[0xc6, 5, 1, 0, 0, 0, 42, 0xb8, 1, 0, 0, 0, 0xc3]);
        let ip = v.image.entry;
        let offset = v.image.offset(ip, 1).unwrap();
        for _ in 0..3 {
            assert!(v.table.track(&v.image, ip..ip + 1));
            assert!(v.image.code_watch().note_write_fault(ip));
            v.image.code_watch().invalidate_code(ip..ip + 1);
        }
        assert!(!v.table.track(&v.image, ip..ip + 1));
        v.tier2 = Some(Box::new(Flow::new(0)));
        for n in [42, 90, 9, 3] {
            v.image.mem[offset + 6] = n;
            assert_eq!(v.run(), Ok(n.into()));
            let cache = &v.tier2.as_ref().unwrap().cache;
            assert!(cache.detached.contains_key(&ip));
            assert!(cache.detached.contains_key(&(ip + 7)));
            assert!(!cache.regions.contains_key(&ip));
            assert!(cache.threads.is_empty());
        }
    }
}
