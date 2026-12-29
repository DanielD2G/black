use super::*;

// Keep all eight halfwords of a SIMD register working through the reduction.
// Widening before min/max halves the number of indices processed per vector.
fn bounds16(data: &[u8]) -> (u32, u32) {
    let indices = data.as_chunks::<2>().0;
    if indices.is_empty() {
        return (u32::MAX, 0);
    }
    let (lo, hi) = indices
        .iter()
        .map(|&v| u16::from_le_bytes(v))
        .fold((u16::MAX, 0), |(lo, hi), i| (lo.min(i), hi.max(i)));
    (u32::from(lo), u32::from(hi))
}

pub(super) fn vertices(
    ranges: &mut Vec<Range<u64>>,
    state: &State,
    args: &Args,
    slots: u32,
    img: &dyn Guest,
    buffers: &Uploads,
) -> Result<(i64, i64)> {
    // Indirect arguments and mapped indices can both change after Close.
    let (first, last) = if args.indexed {
        let index = state.index;
        let span = args.span(index);
        let len = (span.count * span.width) as usize;
        let start = (u64::from(index.id) << 32) + u64::from(span.start);
        ranges.push(start..start + len as u64);
        if slots == 0 {
            return Ok((0, 0));
        }
        let buffer = buffers.get(index.id)?;
        if span.start as usize + len > buffer.size {
            return Err("D3D12 index range outside allocation".into());
        }
        let data = img.bytes(buffer.address + u64::from(span.start), len)?;
        let (lo, hi) = if span.width == 2 {
            bounds16(data)
        } else {
            data.as_chunks::<4>()
                .0
                .iter()
                .map(|&v| u32::from_le_bytes(v))
                .fold((u32::MAX, 0), |(lo, hi), i| (lo.min(i), hi.max(i)))
        };
        (
            i64::from(lo) + i64::from(args.base),
            i64::from(hi) + i64::from(args.base),
        )
    } else {
        if slots == 0 {
            return Ok((0, 0));
        }
        (
            i64::from(args.first),
            i64::from(args.first) + i64::from(args.count) - 1,
        )
    };
    Ok((first, last))
}

/// The draw of a command, if it is one.
fn draw(command: &Command) -> Option<&Call> {
    match command {
        Command::Draw(call)
        | Command::Surface(surfaces::Operation {
            action: surfaces::Action::Draw(call),
            ..
        }) => Some(call),
        _ => None,
    }
}

// A borrowed heap can still have a separate guest copy. Only a shared
// mapping makes a wide upload free. In that case the ordinary draw still
// checks index values, but we need not read them here to narrow a copy.
pub(super) fn needs_selection(
    ranges: &[Range<u64>],
    buffers: &Uploads,
    shared: impl Fn(usize, u64) -> bool,
) -> bool {
    ranges.iter().any(|span| {
        if span.end - span.start < 256 << 10 {
            return false;
        }
        let id = (span.start >> 32) as u32;
        let Ok(buffer) = buffers.get(id) else {
            return true;
        };
        span.end - (u64::from(id) << 32) > buffer.size as u64
            || !buffer.home.is_some_and(|(heap, at)| shared(heap, at))
    })
}

// Vertex views on persistent upload rings can span tens of MiB. Select
// records after Close, when the guest has finished writing the index data.
// Keep the original plan for indirect and GPU-local indices, which can
// change earlier in this same command list. Look for those first: the
// indices of the other draws are long to read.
pub(super) fn select(
    ranges: &mut Vec<Range<u64>>,
    commands: &[Command],
    img: &dyn Guest,
    buffers: &Uploads,
) -> Result<bool> {
    ranges.clear();
    let known = |command| match draw(command) {
        Some(call) => {
            matches!(&call.args, Draws::Direct(args)
                if !args.indexed || call.state.index.id != LOCAL)
        }
        None => !matches!(command, Command::Indirect(_)),
    };
    if !commands.iter().all(known) {
        return Ok(false);
    }
    for call in commands.iter().filter_map(draw) {
        let Draws::Direct(args) = &call.args else {
            continue;
        };
        let state = &call.state;
        let program = state.graphics().ok_or("missing D3D12 graphics pipeline")?;
        let mut slots = program.slots & !state.local_slots;
        let (first, last) = vertices(ranges, state, args, slots, img, buffers)?;
        while slots != 0 {
            let i = slots.trailing_zeros() as usize;
            slots &= slots - 1;
            let stream = state.streams[i];
            if stream.id == 0 {
                continue;
            }
            let mut rate = 0;
            let mut width = 0;
            for attr in program
                .shaders
                .attributes
                .iter()
                .filter(|a| a.slot as usize == i)
            {
                rate = attr.rate;
                width = width.max(attr.end());
            }
            let (lo, hi) = match (args.instances - 1).checked_div(rate) {
                None => (first, last),
                Some(steps) => {
                    let start = i64::from(args.instance_start);
                    (start, start + i64::from(steps))
                }
            };
            let limit = i64::from(state.limits[i]);
            let offset = i64::from(stream.offset);
            let stride = i64::from(stream.stride);
            let start = offset + lo * stride;
            // The backend reads zero past the end of the view.
            let end = (offset + hi * stride + i64::from(width)).min(limit);
            // Preserve the backend's exact validation and diagnostic on
            // invalid indices and overflowing bases.
            if lo < 0 || hi < lo || width == 0 {
                return Ok(false);
            }
            if start < end {
                let base = u64::from(stream.id) << 32;
                ranges.push(base + start as u64..base + end as u64);
            }
        }
    }
    Ok(!ranges.is_empty())
}

#[test]
fn a_draw_with_indices_in_the_device_keeps_the_plan_before_others_are_read() {
    struct Nothing;
    impl Guest for Nothing {
        fn bytes(&self, _: u64, _: usize) -> Result<&[u8]> {
            panic!("read for nothing")
        }
    }
    let draw = |indexed, id| {
        let mut state = State {
            target: Some(Output::Primary(1)),
            ..Default::default()
        };
        state.index.id = id;
        let args = Args {
            count: 3,
            instances: 1,
            first: 0,
            indexed,
            base: 0,
            instance_start: 0,
        };
        Arc::new(state).draw(None, Draws::Direct(args))
    };
    let mut ranges = Vec::new();
    let mut select = |commands: &[Command]| {
        let uploads = Uploads::default();
        super::geometry::select(&mut ranges, commands, &Nothing, &uploads)
    };
    // The first one would fail, as it has no pipeline.
    assert!(!select(&[draw(true, 1), draw(true, LOCAL)]).unwrap());
    assert!(select(&[draw(true, 1), draw(false, LOCAL)]).is_err());
}

#[test]
fn narrow_index_bounds_match_wide_reduction_at_unaligned_offsets() {
    let mut data = vec![0xab];
    for i in 0..131u16 {
        data.extend_from_slice(&i.wrapping_mul(541).wrapping_add(0x8000).to_le_bytes());
    }
    data.extend_from_slice(&[0xff, 0xff, 0, 0]);
    for start in 0..=3 {
        for end in start..=data.len() {
            let bytes = &data[start..end];
            let wide = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u32::from(b[0]) | u32::from(b[1]) << 8)
                .fold((u32::MAX, 0), |(lo, hi), i| (lo.min(i), hi.max(i)));
            assert_eq!(bounds16(bytes), wide);
        }
    }
    assert_eq!(bounds16(&[0xff, 0xff]), (65535, 65535));
}

#[test]
fn only_shared_wide_views_can_skip_index_selection() {
    let mut uploads = Uploads::default();
    let size = 256 << 10;
    for (id, home) in [(1, Some((7, 64))), (2, Some((9, 0))), (3, None)] {
        uploads.add(
            id,
            Buffer {
                handle: id,
                address: 0,
                size,
                srv_serial: None,
                home,
            },
            id << 32,
        );
    }
    let view = |id: u64, len: usize| id << 32..(id << 32) + len as u64;
    let needs =
        |ranges: &[Range<u64>]| needs_selection(ranges, &uploads, |heap, at| (heap, at) == (7, 64));
    assert!(!needs(&[view(1, size), view(3, size - 1)]));
    assert!(needs(&[view(1, size), view(2, size)]));
    assert!(needs(&[view(3, size)]));
    assert!(needs(&[view(4, size)]));
    assert!(needs(&[view(1, size + 1)]));
}
