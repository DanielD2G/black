use super::*;

fn bounds(values: impl Iterator<Item = u32>) -> (u32, u32) {
    values.fold((u32::MAX, 0), |(lo, hi), i| (lo.min(i), hi.max(i)))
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
            bounds(
                data.as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&v| u16::from_le_bytes(v) as u32),
            )
        } else {
            bounds(
                data.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|&v| u32::from_le_bytes(v)),
            )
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

// Vertex views on persistent upload rings can span tens of MiB. Select
// records after Close, when the guest has finished writing the index data.
// Keep the original plan for indirect and GPU-local indices, which can
// change earlier in this same command list.
pub(super) fn select(
    ranges: &mut Vec<Range<u64>>,
    commands: &[Command],
    img: &dyn Guest,
    buffers: &Uploads,
) -> Result<bool> {
    ranges.clear();
    for command in commands {
        let call = match command {
            Command::Draw(call)
            | Command::Surface(surfaces::Operation {
                action: surfaces::Action::Draw(call),
                ..
            }) => call,
            Command::Indirect(_) => return Ok(false),
            _ => continue,
        };
        let Draws::Direct(args) = &call.args else {
            return Ok(false);
        };
        let state = &call.state;
        if args.indexed && state.index.id == LOCAL {
            return Ok(false);
        }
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
