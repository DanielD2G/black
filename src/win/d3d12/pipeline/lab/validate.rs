pub(super) fn valid_draw_count(count: u32, lines: u32) -> bool {
    (1..=1 << 20).contains(&count)
        && match lines {
            0 => count.is_multiple_of(3),
            1 => count.is_multiple_of(2),
            _ => false,
        }
}

#[cfg(any(test, feature = "apk"))]
pub(super) fn slot(id: u32, max: usize) -> Result<usize, &'static str> {
    let i = id.wrapping_sub(1) as usize;
    (i < max)
        .then_some(i)
        .ok_or("invalid D3D12 display resource slot")
}

#[cfg(any(test, feature = "apk"))]
pub(super) fn draw_bounds(
    buffers: &[u32],
    size: [u32; 2],
    view: [u32; 9],
    (stride, has_attributes): (u32, bool),
    lines: u32,
    viewport: [f32; 6],
    scissor: [u32; 4],
) -> Result<(), &'static str> {
    let [
        id,
        offset,
        limit,
        indices,
        index_offset,
        format,
        base,
        first,
        count,
    ] = view;
    if !valid_draw_count(count, lines) {
        return Err("invalid D3D12 vertex count");
    }
    if has_attributes {
        if !(4..=2048).contains(&stride)
            || !stride.is_multiple_of(4)
            || limit > buffers[slot(id, buffers.len())?]
            || !offset.is_multiple_of(4)
            || offset >= limit
            || limit - offset < stride
        {
            return Err("invalid D3D12 vertex view");
        }
    } else if (id | offset | limit | stride) != 0 {
        return Err("unexpected D3D12 vertex view");
    }
    if indices != 0 {
        let width = match format {
            57 => 2,
            42 => 4,
            _ => return Err("invalid D3D12 display index format"),
        };
        let capacity = buffers[slot(indices, buffers.len())?];
        if !index_offset.is_multiple_of(width)
            || index_offset > capacity
            || first as u64 + count as u64 > ((capacity - index_offset) / width) as u64
        {
            return Err("invalid D3D12 display index range");
        }
    } else if (index_offset | format | base) != 0
        || first.checked_add(count - 1).is_none()
        || has_attributes && first as u64 + count as u64 > ((limit - offset) / stride) as u64
    {
        return Err("invalid D3D12 display vertex range");
    }
    let [x, y, w, h, a, z] = viewport;
    let [l, t, r, d] = scissor;
    if !(x >= 0.
        && y >= 0.
        && w > 0.
        && h > 0.
        && x + w <= size[0] as f32
        && y + h <= size[1] as f32
        && a >= 0.
        && a <= z
        && z <= 1.
        && r > 0
        && d > 0
        && l <= size[0]
        && t <= size[1]
        && r <= size[0] - l
        && d <= size[1] - t)
    {
        return Err("invalid D3D12 display viewport or scissor");
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    const VIEW: [u32; 9] = [1, 0, 128, 1, 128, 57, u32::MAX, 1, 3];
    const VP: [f32; 6] = [320., 54., 640., 432., 0., 1.];
    const CLIP: [u32; 4] = [0, 0, 960, 540];
    #[test]
    fn validates_index_and_vertex_ranges() {
        let valid = |view| draw_bounds(&[136], [960, 540], view, (32, true), 0, VP, CLIP).is_ok();
        assert!(valid(VIEW));
        assert!(valid([1, 0, 128, 0, 0, 0, 0, 1, 3]));
        assert!(valid([1, 0, 96, 1, 96, 42, 0, 0, 3]));
        for (index, value) in [
            (0, 0),
            (1, 3),
            (2, 137),
            (3, u32::MAX),
            (4, 129),
            (5, 42),
            (7, u32::MAX),
            (8, 0),
            (8, 4),
        ] {
            let mut view = VIEW;
            view[index] = value;
            assert!(!valid(view));
        }
        assert!(!valid([1, 0, 128, 0, 0, 0, 0, u32::MAX, 3]));
    }
    #[test]
    fn line_lists_require_pairs_and_respect_direct_and_index_bounds() {
        let valid = |view| draw_bounds(&[136], [960, 540], view, (32, true), 1, VP, CLIP).is_ok();
        for count in [0, 1, 2, 3, 4, 6] {
            let expected = matches!(count, 2 | 4);
            assert_eq!(valid([1, 0, 128, 0, 0, 0, 0, 0, count]), expected);
            assert_eq!(valid([1, 0, 128, 1, 128, 57, 0, 0, count]), expected);
        }
        assert!(!valid([1, 0, 128, 1, 128, 57, 0, 1, 4]));
        assert!(!valid([1, 0, 128, 0, 0, 0, 0, 1, 4]));
        assert!(super::valid_draw_count(1 << 20, 1));
        assert!(!super::valid_draw_count((1 << 20) + 2, 1));
        assert!(!super::valid_draw_count(6, 2));
    }

    #[test]
    fn large_triangle_lists_preserve_vertex_and_index_bounds() {
        let valid = |capacity, view| {
            draw_bounds(&[capacity], [960, 540], view, (4, true), 0, VP, CLIP).is_ok()
        };
        for count in [38_169, 65_538, (1 << 20) - 1] {
            let limit = count * 4;
            let vertices = [1, 0, limit, 0, 0, 0, 0, 0, count];
            assert!(valid(limit, vertices));
            assert!(!valid(limit - 1, vertices));
            for (format, width) in [(57, 2), (42, 4)] {
                let end = 128 + width * (count + 3);
                let indexed = [1, 0, 128, 1, 128, format, u32::MAX, 3, count];
                assert!(valid(end, indexed));
                assert!(!valid(end - 1, indexed));
            }
        }
        for count in [0, 38_168, (1 << 20) + 2, u32::MAX] {
            assert!(!valid(u32::MAX, [1, 0, 128, 1, 128, 57, 0, 0, count]));
        }
    }
    #[test]
    fn vertex_id_only_draws_need_no_vertex_view_but_still_validate_indices() {
        let valid = |view| draw_bounds(&[6], [960, 540], view, (0, false), 0, VP, CLIP).is_ok();
        let direct = [0, 0, 0, 0, 0, 0, 0, 17, 3];
        assert!(valid(direct));
        assert!(valid([0, 0, 0, 1, 0, 57, 2, 0, 3]));
        assert!(!valid([0, 0, 0, 1, 0, 57, 2, 1, 3]));
        assert!(!valid([0, 0, 0, 0, 0, 0, 0, u32::MAX, 3]));
        assert!(!valid([1, 0, 0, 0, 0, 0, 0, 0, 3]));
        assert!(!valid([0; 9]));
        assert!(draw_bounds(&[], [960, 540], direct, (0, true), 0, VP, CLIP).is_err());
        assert!(draw_bounds(&[], [960, 540], direct, (4, false), 0, VP, CLIP).is_err());
    }
    #[test]
    fn rejects_invalid_viewport_and_scissor() {
        let valid =
            |vp, clip| draw_bounds(&[136], [960, 540], VIEW, (32, true), 0, vp, clip).is_ok();
        for i in 0..6 {
            let mut vp = VP;
            vp[i] = f32::NAN;
            assert!(!valid(vp, CLIP));
        }
        for clip in [
            [0, 0, 0, 1],
            [1, 0, 960, 540],
            [0, 1, 960, 540],
            [u32::MAX, 0, 2, 1],
            [0, 0, u32::MAX, 1],
        ] {
            assert!(!valid(VP, clip));
        }
    }
}
