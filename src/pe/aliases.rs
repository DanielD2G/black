#[cfg(test)]
mod tests {
    use crate::tests::vm;

    #[test]
    fn modifying_a_different_virtual_view_restarts_the_active_block() {
        for split in [false, true] {
            for explicit in [true, false] {
                let mut v = vm(&[0xc3]);
                let rx = 0x6_0000_0000;
                let rw = rx + 0x10000;
                v.image.test_shared_views(&[
                    (rx, 65536, 4096, if explicit { 2 } else { 0x20 }),
                    (rw, 0, 65536 + 4096, 4),
                ]);
                let p = v.image.writable(rw + 65536, 9).unwrap();
                v.image.mem[p..p + 9].copy_from_slice(&[0xc6, 3, 42, 0xb8, 1, 0, 0, 0, 0xc3]);
                if explicit {
                    v.image.exec.push(rx..rx + 9);
                }
                v.cpu.gpr[3] = rw + 65540;
                v.image.entry = rx;
                v.split_stores = split;
                assert_eq!(v.run(), Ok(42), "split {split} explicit {explicit}");
                assert!(v.image.touches_code(rw + 65535, 2));
                assert!(!v.image.touches_code(rw + 65535, 1));
                if explicit {
                    assert!(!v.image.touches_code(rw + 65545, 1));
                    v.image.exec.pop();
                } else {
                    v.image.windows[0].protection = 2;
                }
                assert!(!v.image.touches_code(rw + 65540, 1));
            }
        }
    }
}
