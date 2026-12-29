use super::*;

impl InputSignature {
    pub(in crate::win::d3d12) fn accepts_argument(
        &self,
        slot: usize,
        kind: u32,
        offset: u32,
        len: u32,
    ) -> bool {
        match self.0.parameters.get(slot) {
            Some(Parameter::Constants { count, .. }) if kind == 5 || kind == 11 => {
                len != 0 && offset < *count && len <= *count - offset
            }
            Some(Parameter::Address(ty, _)) => kind == *ty + 4,
            _ => false,
        }
    }
}

impl Roots {
    pub(in crate::win::d3d12) fn snapshot(&self) -> Bindings {
        Bindings {
            heaps: self.heaps,
            bound: self.bound.each_ref().map(copy_bound),
        }
    }

    pub(in crate::win::d3d12) fn set_argument(
        &mut self,
        compute: bool,
        slot: usize,
        offset: usize,
        values: &[u32],
    ) {
        let bound = self.bound[usize::from(compute)].as_mut().unwrap();
        match bound.layout.parameters[slot] {
            Parameter::Constants { first, .. } => {
                let start = first + offset;
                bound.constants[start..start + values.len()].copy_from_slice(values);
            }
            Parameter::Address(_, _) => {
                bound.values[slot] = u64::from(values[0]) | (u64::from(values[1]) << 32);
            }
            _ => unreachable!(),
        }
        bound.invalidate(slot);
    }
}

fn copy_bound(src: &Option<Box<Bound>>) -> Option<Box<Bound>> {
    src.as_ref().map(|b| {
        Box::new(Bound {
            samples: Default::default(),
            layout: Arc::clone(&b.layout),
            constants: b.constants,
            values: b.values,
        })
    })
}

impl Bindings {
    pub(in crate::win::d3d12) fn replay(&self) -> Self {
        Self {
            heaps: self.heaps,
            bound: self.bound.each_ref().map(copy_bound),
        }
    }
}
