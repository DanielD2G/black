use super::*;

fn array() -> Surface {
    let mut s = test_texture(ALLOW_DEPTH, DEPTH_WRITE);
    s.desc = [3, 0, 0, 0, 2048, 0, 2048, 0x10001, 40, 1, 0, 0, ALLOW_DEPTH];
    s.layers = 8;
    s
}

#[test]
fn d32_checked_ranges_preserve_the_parent_and_read_only_flag() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let s = array();
    let ptr = img.stack - 256;
    let out = ptr + 128;
    s.dsv(std::ptr::null_mut(), &mut img, 0, out)?;
    assert_eq!(words::<4>(&img, out + 16)?, [40, 0, 0, 8]);
    for (first, count, length) in [(0, 1, 1), (7, u32::MAX, 1), (2, u32::MAX, 6), (2, 3, 3)] {
        swap::write(&mut img, ptr, &[40, 4, 1, 0, first, count])?;
        s.dsv(std::ptr::null_mut(), &mut img, ptr, out)?;
        assert_eq!(img.read64(out)?, s.key.handle);
        assert_eq!(img.read64(out + 8)?, s.key.serial);
        assert_eq!(words::<4>(&img, out + 16)?, [40, 1, first, length]);
    }
    // A plain view reads the first slice.
    swap::write(&mut img, ptr, &[40, 3, 1, 0, 0, 0])?;
    s.dsv(std::ptr::null_mut(), &mut img, ptr, out)?;
    assert_eq!(words::<4>(&img, out + 16)?, [40, 1, 0, 1]);
    for (slot, value) in [
        (0, 39),
        (0, 20),
        (1, 5),
        (2, 2),
        (3, 1),
        (4, 8),
        (4, u32::MAX),
        (5, 0),
        (5, 7),
        (5, u32::MAX - 1),
    ] {
        let mut bad = [40, 4, 0, 0, 2, 1];
        bad[slot] = value;
        swap::write(&mut img, ptr, &bad)?;
        assert!(
            s.dsv(std::ptr::null_mut(), &mut img, ptr, out).is_err(),
            "{bad:?}"
        );
    }
    Ok(())
}

#[test]
fn d32_split_uses_one_heap_range_and_independent_subresource_states() -> Result<()> {
    let mut root = array();
    let mut desc = root.desc;
    desc[7] = 0x10000 | root.layers;
    assert_eq!(layout::allocation(&desc), Some((128 << 20, 65536)));
    let mut g = Graphics::default();
    g.current = 10;
    g.recording = true;
    g.lists.insert(10, CommandList::default());
    let mut img = crate::tests::vm(&[0xc3]).image;
    let addr = img.stack - 256;
    let key = root.key;
    let mut expected = Vec::new();
    for index in 0..root.layers {
        let handle = root.layer_handle(index)?;
        let mut slice = array();
        slice.key = Reference {
            handle,
            serial: key.serial + u64::from(index),
        };
        slice.layers = if index == 0 { root.layers } else { 1 };
        expected.push(slice.key);
        g.surfaces.insert(handle, slice);
    }
    assert_eq!(g.surfaces.len(), 8);
    let mut record = |g: &mut Graphics, index: u32| {
        img.put64(addr, 0)?;
        img.put64(addr + 8, key.handle)?;
        swap::write(&mut img, addr + 16, &[index, DEPTH_WRITE, COPY_SOURCE])?;
        g.transition(&img, 1, addr)
    };
    assert!(record(&mut g, 8).is_err());
    assert!(g.commands.is_empty());
    record(&mut g, 6)?;
    record(&mut g, u32::MAX)?;
    for (cmd, expected) in g
        .commands
        .iter()
        .zip(std::iter::once(&expected[6]).chain(&expected))
    {
        let Command::Surface(Operation {
            key,
            action: Action::Transition(DEPTH_WRITE, COPY_SOURCE),
        }) = cmd
        else {
            panic!()
        };
        assert!(key == expected);
    }
    assert_eq!(g.commands.len(), 9);
    assert!(root.transition(DEPTH_WRITE, COPY_DEST));
    assert!(root.copy_access(COPY_DEST, 0).is_ok());
    assert!(root.copy_access(COPY_SOURCE, 0).is_ok());
    assert!(root.transfer(40, 2048, 2048, 0));
    assert!(!root.transfer(40, 2048, 2048, 1));
    // Any format of the family names the same texels in a buffer.
    assert!(root.transfer(39, 2048, 2048, 0));
    assert!(root.transfer(41, 2048, 2048, 0));
    assert!(!root.transfer(28, 2048, 2048, 0));
    assert!(
        root.barrier(0, 0, COPY_DEST, COPY_SOURCE | DEPTH_READ)
            .is_ok()
    );
    for state in [
        COPY_SOURCE | COPY_DEST,
        COPY_DEST | DEPTH_READ,
        COPY_SOURCE | DEPTH_WRITE,
        UAV,
        RENDER_TARGET,
    ] {
        assert!(root.barrier(0, 0, COPY_DEST, state).is_err());
    }
    root.desc[8] = 20;
    assert!(!root.transfer(20, 2048, 2048, 0));
    // The stencil plane follows the depth plane, and a buffer holds one of them.
    for (sub, format, fits) in [
        (0, 39, true),
        (0, 41, true),
        (0, 60, false),
        (1, 60, true),
        (1, 62, true),
        (1, 39, false),
        (2, 60, false),
    ] {
        assert_eq!(root.transfer(format, 2048, 2048, sub), fits);
    }
    let slices = root.layers;
    assert_eq!(root.slice(3)?, (root.layer_handle(3)?, 0));
    assert_eq!(root.slice(slices + 3)?, (root.layer_handle(3)?, 1));
    assert!(root.slice(slices * 2).is_err());
    assert!(root.barrier(0, u32::MAX, DEPTH_WRITE, COPY_SOURCE).is_ok());
    Ok(())
}
