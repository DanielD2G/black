use super::*;
use std::sync::{PoisonError, RwLock};

struct Buffer {
    len: u64,
    // Where its heap ends, and where it begins there.
    end: u64,
    offset: u64,
    kind: u32,
    serial: u64,
    // The upload slot, or zero.
    upload: u32,
}

/// The buffers by GPU address, for threads that do not have the device.
#[derive(Default)]
pub(in crate::win::d3d12) struct Addresses(RwLock<BTreeMap<(u64, u64), Buffer>>);

impl Addresses {
    /// Finds the buffer that holds a range, like `Memory::address_range`.
    fn find<R>(&self, addr: u64, len: u64, found: impl FnOnce(u64, u64, &Buffer) -> R) -> Option<R> {
        let buffers = self.0.read().unwrap_or_else(PoisonError::into_inner);
        for (&(base, id), buffer) in buffers.range(..=(addr, u64::MAX)).rev() {
            if addr >= buffer.end {
                break;
            }
            let offset = addr - base;
            if len != 0 && offset <= buffer.len && len <= buffer.len - offset {
                return Some(found(offset, id, buffer));
            }
        }
        None
    }

    pub(in crate::win::d3d12) fn locate(&self, addr: u64, len: u64, align: u64) -> bool {
        addr.is_multiple_of(align)
            && self.find(addr, len, |_, _, buffer| buffer.kind != READBACK) == Some(true)
    }

    /// The upload slot, or `local`, the offset and the buffer of a vertex or
    /// index view.
    pub(in crate::win::d3d12) fn input(
        &self,
        addr: u64,
        size: u32,
        align: u32,
        local: u32,
    ) -> Option<(u32, u32, Reference)> {
        if !addr.is_multiple_of(u64::from(align)) {
            return None;
        }
        self.find(addr, size.into(), |offset, handle, buffer| {
            match buffer.kind {
                UPLOAD => Some((buffer.upload, offset as u32, Reference::default())),
                DEFAULT => {
                    let serial = buffer.serial;
                    let offset = (buffer.offset + offset) as u32;
                    Some((local, offset, Reference { handle, serial }))
                }
                _ => None,
            }
        })?
    }

    pub(super) fn add(&self, gpu: u64, id: u64, block: &Block, region: &Region, upload: u32) {
        let buffer = Buffer {
            len: region.len,
            end: block.gpu + block.desc.size,
            offset: region.offset,
            kind: block.desc.props[0],
            serial: region.serial,
            upload,
        };
        let mut buffers = self.0.write().unwrap_or_else(PoisonError::into_inner);
        buffers.insert((gpu, id), buffer);
    }

    pub(super) fn remove(&self, gpu: u64, id: u64) {
        let mut buffers = self.0.write().unwrap_or_else(PoisonError::into_inner);
        buffers.remove(&(gpu, id));
    }
}
