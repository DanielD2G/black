use super::*;

pub(super) enum Draws {
    Direct(Args),
    Indirect(Box<Batch>),
}

pub(super) struct Batch {
    args: memory::UploadSlice,
    count: Option<memory::UploadSlice>,
    stride: usize,
    max: u32,
    indexed: bool,
}

impl Draws {
    pub(super) fn indirect(g: &Graphics, img: &Image, cpu: &Cpu) -> Result<Option<Self>> {
        let signature = g
            .signatures
            .get(&cpu.gpr[2])
            .ok_or("invalid D3D12 command signature")?;
        let indexed = match signature.action {
            indirect::Action::Draw => false,
            indirect::Action::DrawIndexed => true,
            _ => return Err(signature.unsupported()),
        };
        let max = cpu.gpr[8] as u32;
        if max == 0 {
            return Ok(None);
        }
        if max > 65536 {
            return Err("too many D3D12 indirect draws".into());
        }
        let sp = cpu.gpr[4];
        let offset = img.read64(sp + 40)?;
        let counter = img.read64(sp + 48)?;
        let count_offset = img.read64(sp + 56)?;
        let stride = signature.stride;
        let size = u64::from(stride) * u64::from(max - 1) + if indexed { 20 } else { 16 };
        let args = g.memory.upload_slice(cpu.gpr[9], offset, size)?;
        let count = if counter == 0 {
            None
        } else {
            Some(g.memory.upload_slice(counter, count_offset, 4)?)
        };
        Ok(Some(Self::Indirect(Box::new(Batch {
            args,
            count,
            stride: stride as usize,
            max,
            indexed,
        }))))
    }

    pub(super) fn index_span(&self, state: &State) -> Result<Option<memory::Span>> {
        match self {
            Self::Direct(args) => {
                args.validate(state)?;
                Ok(args.indexed.then(|| args.span(state.index)))
            }
            Self::Indirect(batch) if batch.indexed => {
                if state.index.id == LOCAL || state.index_count == 0 {
                    return Err("D3D12 indirect indexed draw requires an upload index view".into());
                }
                Ok(Some(memory::Span {
                    start: state.index.offset,
                    count: state.index_count,
                    width: if state.index.format == 57 { 2 } else { 4 },
                }))
            }
            _ => Ok(None),
        }
    }

    #[inline]
    pub(super) fn visit(
        &self,
        state: &State,
        memory: &memory::Memory,
        img: &Image,
        mut issue: impl FnMut(&Args) -> Result<()>,
    ) -> Result<()> {
        match self {
            Self::Direct(args) => issue(args),
            Self::Indirect(batch) => batch.visit(state, memory, img, &mut issue),
        }
    }
}

impl Batch {
    fn visit(
        &self,
        state: &State,
        memory: &memory::Memory,
        img: &Image,
        issue: &mut impl FnMut(&Args) -> Result<()>,
    ) -> Result<()> {
        // Upload contents can change between Close and ExecuteCommandLists.
        let n = match &self.count {
            Some(view) => self.max.min(u32::from_le_bytes(
                view.read(memory, img)?.try_into().unwrap(),
            )),
            None => self.max,
        };
        let bytes = self.args.read(memory, img)?;
        let mut work = 0u64;
        for row in bytes.chunks(self.stride).take(n as usize) {
            let args = Args::read_indirect(row, self.indexed)?;
            if args.count == 0 || args.instances == 0 {
                continue;
            }
            args.validate(state)?;
            work += u64::from(args.count) * u64::from(args.instances);
            if work > 1 << 26 {
                return Err("D3D12 indirect draw batch exceeds execution limits".into());
            }
            issue(&args)?;
        }
        Ok(())
    }
}

impl Args {
    fn read_indirect(row: &[u8], indexed: bool) -> Result<Self> {
        let words = row.as_chunks::<4>().0;
        if words.len() < 4 + usize::from(indexed) {
            return Err("truncated D3D12 indirect draw".into());
        }
        let field = |i: usize| u32::from_le_bytes(words[i]);
        Ok(Self {
            count: field(0),
            instances: field(1),
            first: field(2),
            indexed,
            base: if indexed { field(3) as i32 } else { 0 },
            instance_start: field(3 + usize::from(indexed)),
        })
    }

    fn validate(&self, state: &State) -> Result<()> {
        if u64::from(self.count) * u64::from(self.instances) > 1 << 26
            || self
                .instance_start
                .checked_add(self.instances - 1)
                .is_none()
        {
            return Err("D3D12 draw exceeds execution limits".into());
        }
        if self.indexed
            && (self.first > state.index_count || self.count > state.index_count - self.first)
        {
            return Err("D3D12 index buffer view out of range".into());
        }
        Ok(())
    }
}

#[test]
fn indirect_records_distinguish_signed_base_from_instance_start() {
    let row = [6u32, 2, 1, (-3i32) as u32, 7, 99].map(u32::to_le_bytes);
    let data = row.as_flattened();
    let indexed = Args::read_indirect(data, true).unwrap();
    assert_eq!((indexed.base, indexed.instance_start), (-3, 7));
    let direct = Args::read_indirect(data, false).unwrap();
    assert_eq!((direct.base, direct.instance_start), (0, (-3i32) as u32));
    assert!(Args::read_indirect(&data[..16], true).is_err());
    assert!(Args::read_indirect(&data[..15], false).is_err());
}
