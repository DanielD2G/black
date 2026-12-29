use super::*;
use std::borrow::Cow;

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Bound12 {
    pub(super) resource: *const c_void,
    pub(super) format: u32,
    pub(super) sampler: [u32; 13],
}

const _: () = assert!(std::mem::size_of::<Bound12>() == 64);

#[derive(Default)]
pub(super) struct Samples {
    items: Vec<Bound12>,
    #[cfg(feature = "ssbo-dxil")]
    views: Vec<memory::BufferRequest>,
    #[cfg(feature = "ssbo-dxil")]
    ranges: Vec<memory::StorageRange>,
    #[cfg(feature = "ssbo-dxil")]
    scatter: Vec<u32>,
    residents: spirv::resident::Cache,
}

type IndexedRun = (*const State, [(u64, u64); 2]);

pub(in crate::win::d3d12) struct Execution<'a> {
    pub(super) roots: &'a roots::Roots,
    pub(super) image: &'a dyn Guest,
    pub(super) uploads: &'a Uploads,
    pub(super) items: &'a mut Vec<Bound12>,
    #[cfg(feature = "ssbo-dxil")]
    pub(super) views: &'a mut Vec<memory::BufferRequest>,
    #[cfg(feature = "ssbo-dxil")]
    pub(super) ranges: &'a mut Vec<memory::StorageRange>,
    #[cfg(feature = "ssbo-dxil")]
    pub(super) scatter: &'a mut Vec<u32>,
    pub(super) scratch: spirv::Scratch,
    pub(super) pads: Pads,
    pub(super) residents: &'a mut spirv::resident::Cache,
    // An occlusion query is counting the samples of the next draw.
    pub(in crate::win::d3d12) counting: bool,
    last: *const roots::Tables,
    pub(super) indexed: Option<IndexedRun>,
}

impl Samples {
    pub(super) fn begin(&mut self) {
        self.residents.begin();
    }

    pub(super) fn forget(&mut self) {
        self.residents.forget();
    }

    pub(super) fn look_ahead(
        &mut self,
        gpu: *mut c_void,
        roots: &roots::Roots,
        cx: &mut spirv::resident::Context<'_, '_>,
        stop: &dyn Fn() -> bool,
    ) -> Result<bool> {
        self.residents.look_ahead(gpu, roots, cx, stop)
    }

    pub(super) fn prepare<'a>(
        &'a mut self,
        roots: &'a roots::Roots,
        image: &'a dyn Guest,
        uploads: &'a Uploads,
    ) -> Execution<'a> {
        Execution {
            roots,
            image,
            uploads,
            items: &mut self.items,
            #[cfg(feature = "ssbo-dxil")]
            views: &mut self.views,
            #[cfg(feature = "ssbo-dxil")]
            ranges: &mut self.ranges,
            #[cfg(feature = "ssbo-dxil")]
            scatter: &mut self.scatter,
            scratch: Default::default(),
            pads: Pads::new(),
            residents: &mut self.residents,
            counting: false,
            last: std::ptr::null(),
            indexed: None,
        }
    }
}

/// The constants that a shader declares. It reads zeros where the view, or the
/// buffer, ends before them, and from a null view.
pub(in crate::win::d3d12) fn constant_data<'a>(
    image: &'a dyn Guest,
    uploads: &Uploads,
    address: u64,
    size: u32,
    bytes: u32,
) -> Result<Cow<'a, [u8]>> {
    if bytes == 0 {
        return Err("empty D3D12 constant buffer binding".into());
    }
    let short = |data: &[u8]| {
        let mut padded = vec![0; bytes as usize];
        padded[..data.len()].copy_from_slice(data);
        Ok(padded.into())
    };
    if (address, size) == (0, 0) {
        return short(&[]);
    }
    let wanted = size.min(bytes);
    let (id, offset) = uploads
        .locate(address, wanted.into(), 256)
        .or_else(|| uploads.locate(address, 1, 256))
        .ok_or("D3D12 constant buffer requires a live upload range")?;
    let buffer = uploads.get(id)?;
    let held = (wanted as usize).min(buffer.size - offset as usize);
    let data = image.bytes(buffer.address + u64::from(offset), held)?;
    if held == bytes as usize {
        Ok(data.into())
    } else {
        short(data)
    }
}

/// Constants that need zeros after them, alive until the native call copies them.
pub(in crate::win::d3d12) type Pads = Vec<Vec<u8>>;

pub(in crate::win::d3d12) fn keep(data: Cow<'_, [u8]>, pads: &mut Pads) -> *const c_void {
    match data {
        Cow::Borrowed(data) => data.as_ptr().cast(),
        Cow::Owned(data) => {
            // The address of its bytes does not change when the list grows.
            let ptr = data.as_ptr();
            pads.push(data);
            ptr.cast()
        }
    }
}

pub(in crate::win::d3d12) fn raw_data<'a>(
    image: &'a dyn Guest,
    uploads: &Uploads,
    view: roots::RawView,
    binding: &d3d11::Binding,
) -> Result<&'a [u8]> {
    if binding.layers != d3d11::Binding::RAW || binding.vectors > 512 {
        return Err("D3D12 buffer SRV requires a byte-address or structured binding".into());
    }
    let (buffer, offset, size) = match view {
        roots::RawView::Address(address) => {
            let (id, offset) = uploads
                .locate(address, 4, 4)
                .ok_or("D3D12 root SRV requires a live upload buffer")?;
            let b = uploads.get(id)?;
            let offset = offset as usize;
            (b, offset, (b.size - offset) & !3)
        }
        roots::RawView::Table {
            handle,
            serial,
            offset,
            bytes,
            stride,
        } => {
            if stride != binding.vectors * 4 {
                return Err("D3D12 SRV stride does not match shader".into());
            }
            let id = uploads
                .handles
                .get(&handle)
                .ok_or("D3D12 RAW SRV requires a live upload buffer")?;
            let b = uploads.get(*id)?;
            if b.srv_serial != Some(serial) {
                return Err("stale D3D12 RAW SRV".into());
            }
            (b, offset as usize, bytes as usize)
        }
    };
    if buffer.srv_serial.is_none()
        || size == 0
        || offset > buffer.size
        || size > buffer.size - offset
    {
        return Err("invalid D3D12 RAW SRV range".into());
    }
    image.bytes(buffer.address + offset as u64, size)
}

impl Execution<'_> {
    pub(in crate::win::d3d12) fn end_draw_run(&mut self) {
        self.indexed = None;
    }

    pub(in crate::win::d3d12) fn transition(&mut self) {
        self.end_draw_run();
        self.last = std::ptr::null();
    }

    pub(super) fn resolve(
        &mut self,
        tables: Option<&roots::Tables>,
        bindings: &[d3d11::Binding],
        surfaces: &surfaces::Surfaces,
        target: *mut c_void,
    ) -> Result<&[Bound12]> {
        self.resolve_bound(tables, bindings, surfaces, target, None)
    }

    pub(super) fn resolve_bound(
        &mut self,
        tables: Option<&roots::Tables>,
        bindings: &[d3d11::Binding],
        surfaces: &surfaces::Surfaces,
        target: *mut c_void,
        mut buffer: Option<(u64, &Bound12)>,
    ) -> Result<&[Bound12]> {
        let Some(tables) = tables else {
            return Ok(&[]);
        };
        // Commands keep their tables alive. The guest cannot update the heap during execution.
        let cacheable = buffer.is_none();
        if !cacheable || !std::ptr::eq(self.last, tables) {
            self.transition();
            self.items.clear();
            self.pads.clear();
            self.items.reserve(bindings.len());
            tables.resolve_uploads(self.roots, self.image, self.uploads, |i, sample| {
                let binding = &bindings[i];
                let item = match sample {
                    roots::Sample::StorageBuffer(address) => {
                        if !matches!(
                            binding.layers,
                            d3d11::Binding::FLOAT_BUFFER | d3d11::Binding::SCATTER
                        ) || binding.number != 160
                        {
                            return Err("D3D12 storage buffer slot mismatch".into());
                        }
                        let (_, item) = buffer
                            .take()
                            .filter(|(a, _)| *a == address)
                            .ok_or("missing D3D12 bound storage buffer")?;
                        *item
                    }
                    roots::Sample::Storage {
                        handle,
                        serial,
                        format,
                    } => {
                        let destination = surfaces.get(&handle).ok_or("expired D3D12 UAV")?;
                        Bound12 {
                            resource: destination.storage(serial, format)?,
                            format,
                            sampler: [0; 13],
                        }
                    }
                    roots::Sample::Image {
                        dimension,
                        handle,
                        serial,
                        format,
                        mapping,
                    } => {
                        let source = surfaces
                            .get(&handle)
                            .ok_or("expired D3D12 shader resource")?;
                        if !source.matches_binding(dimension, binding.layers) {
                            return Err("D3D12 shader texture dimension mismatch".into());
                        }
                        let pixel = binding.number >= d3d11::STAGE_SLOTS;
                        let mut sampler = [0; 13];
                        if mapping != roots::IDENTITY {
                            sampler[0] = mapping;
                        }
                        Bound12 {
                            resource: source.sampled(serial, format, pixel, target)?,
                            format,
                            sampler,
                        }
                    }
                    roots::Sample::Raw(view) => {
                        let data = raw_data(self.image, self.uploads, view, binding)?;
                        Bound12 {
                            resource: data.as_ptr().cast(),
                            format: data.len() as u32,
                            sampler: [0; 13],
                        }
                    }
                    roots::Sample::Buffer { address, size } => {
                        let bytes = binding.vectors * 16;
                        let data = constant_data(self.image, self.uploads, address, size, bytes)?;
                        Bound12 {
                            resource: keep(data, &mut self.pads),
                            format: bytes,
                            sampler: [0; 13],
                        }
                    }
                    roots::Sample::Constants(values) => {
                        let bytes = binding.vectors * 16;
                        if bytes == 0 || std::mem::size_of_val(values) < bytes as usize {
                            return Err("D3D12 root constants too short".into());
                        }
                        Bound12 {
                            resource: values.as_ptr().cast(),
                            format: bytes,
                            sampler: [0; 13],
                        }
                    }
                    roots::Sample::Sampler(sampler) => Bound12 {
                        resource: std::ptr::null(),
                        format: 0,
                        sampler,
                    },
                };
                self.items.push(item);
                Ok(())
            })?;
            if buffer.is_some() {
                return Err("unused D3D12 bound storage buffer".into());
            }
            if cacheable {
                self.last = tables;
            }
        }
        Ok(self.items)
    }
}

#[test]
fn raw_ranges_keep_descriptor_bounds_and_generation() {
    let img = crate::tests::vm(&[0xc3]).image;
    let base = img.gs + 0x400;
    let mut uploads = Uploads::default();
    uploads.add(
        17,
        Buffer {
            handle: 0,
            address: base,
            size: 64,
            srv_serial: Some(3),
            home: None,
        },
        0x1000,
    );
    let mut binding = d3d11::Binding {
        number: 161,
        vectors: 0,
        layers: d3d11::Binding::RAW,
    };
    let view = |serial, offset, bytes| roots::RawView::Table {
        handle: 17,
        serial,
        offset,
        bytes,
        stride: 0,
    };
    let root = roots::RawView::Address(0x1010);
    let data = raw_data(&img, &uploads, root, &binding).unwrap();
    assert_eq!(data.len(), 48);
    assert_eq!(
        data.as_ptr(),
        raw_data(&img, &uploads, view(3, 16, 32), &binding)
            .unwrap()
            .as_ptr()
    );
    for bad in [
        view(2, 16, 32),
        view(3, 32, 36),
        view(3, u64::MAX, 4),
        roots::RawView::Address(0x1040),
    ] {
        assert!(raw_data(&img, &uploads, bad, &binding).is_err());
    }
    binding.vectors = 4;
    assert!(raw_data(&img, &uploads, view(3, 16, 32), &binding).is_err());
    let structured = roots::RawView::Table {
        handle: 17,
        serial: 3,
        offset: 16,
        bytes: 32,
        stride: 16,
    };
    assert_eq!(
        raw_data(&img, &uploads, structured, &binding)
            .unwrap()
            .len(),
        32
    );
    binding.vectors = 0;
    assert!(raw_data(&img, &uploads, structured, &binding).is_err());
    binding.layers = 1;
    assert!(raw_data(&img, &uploads, root, &binding).is_err());
}

#[test]
fn constants_past_the_view_or_the_buffer_are_zero() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let base = img.gs + 0x400;
    img.put64(base, 0x1122_3344_5566_7788)?;
    img.put64(base + 256, 7)?;
    let mut uploads = Uploads::default();
    let buffer = Buffer {
        handle: 0,
        address: base,
        size: 260,
        srv_serial: None,
        home: None,
    };
    uploads.add(17, buffer, 0x1000);
    let read = |address, size, bytes| constant_data(&img, &uploads, address, size, bytes);
    let mut expected = [0; 32];
    expected[..8].copy_from_slice(&0x1122_3344_5566_7788u64.to_le_bytes());
    // The whole range is in the buffer, so nothing is copied.
    assert!(matches!(read(0x1000, 256, 32)?, Cow::Borrowed(data) if data == expected));
    let past = read(0x1100, 256, 32)?;
    assert_eq!((past.len(), past[0]), (32, 7));
    assert!(past[1..].iter().all(|&b| b == 0));
    assert_eq!(read(0, 0, 32)?[..], [0; 32]);
    // An address of no buffer stays an error, and so does one past its end.
    assert!(read(0x9000, 256, 32).is_err() && read(0x1200, 256, 32).is_err());
    let mut pads = Pads::new();
    let ptr = keep(past, &mut pads);
    assert_eq!(ptr, pads[0].as_ptr().cast());
    Ok(())
}
