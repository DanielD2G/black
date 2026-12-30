use super::*;

#[derive(Clone, Copy)]
struct Sid(u8, &'static [u32]);

// Player must match the trustee used by BuildSecurityDescriptor.
const PLAYER: Sid = Sid(5, &[21, 1, 1, 1, 1000]);
const PRIMARY_GROUP: Sid = Sid(5, &[21, 1, 1, 1, 513]);
const GROUPS: &[Sid] = &[
    Sid(1, &[0]),  // Everyone
    Sid(2, &[0]),  // Local
    Sid(5, &[4]),  // Interactive
    Sid(5, &[11]), // Authenticated Users
    PRIMARY_GROUP,
    Sid(5, &[32, 545]), // BUILTIN\Users
];
const ENABLED_GROUP: u32 = 0x7;

impl Sid {
    fn len(self) -> usize {
        8 + self.1.len() * 4
    }

    fn write(self, out: &mut [u8], base: u64, field: usize, offset: usize) {
        let word = crate::wow::word() as usize;
        out[field..field + word].copy_from_slice(&(base + offset as u64).to_le_bytes()[..word]);
        let data = &mut out[offset..offset + self.len()];
        let Sid(authority, parts) = self;
        data[0] = 1;
        data[1] = parts.len() as u8;
        data[7] = authority;
        for (dst, rid) in data[8..].as_chunks_mut::<4>().0.iter_mut().zip(parts) {
            dst.copy_from_slice(&rid.to_le_bytes());
        }
    }
}

const TOKEN_USER: u32 = 1;
const TOKEN_GROUPS: u32 = 2;
const TOKEN_OWNER: u32 = 4;
const TOKEN_PRIMARY_GROUP: u32 = 5;
const TOKEN_TYPE: u32 = 8;
const TOKEN_ELEVATION_TYPE: u32 = 18;
const TOKEN_ELEVATION: u32 = 20;
const TOKEN_INTEGRITY_LEVEL: u32 = 25;
const TOKEN_IS_APP_CONTAINER: u32 = 29;

enum Information {
    Value(u32),
    Single(Sid),
    Entry(Sid, u32),
    Groups,
}

impl System {
    pub(super) fn token_information(&self, image: &mut Image, cpu: &Cpu) -> Result<u64> {
        use Information::*;

        let ptr = cpu.gpr[8];
        let len = image.read64(cpu.gpr[4] + 40)?;
        if !self.has_process_token(cpu.gpr[1]) {
            set_error(image, 6)?;
            return Ok(0);
        }
        let info = match cpu.gpr[2] as u32 {
            TOKEN_USER => Entry(PLAYER, 0),
            TOKEN_GROUPS => Groups,
            TOKEN_OWNER => Single(PLAYER),
            TOKEN_PRIMARY_GROUP => Single(PRIMARY_GROUP),
            TOKEN_TYPE | TOKEN_ELEVATION_TYPE => Value(1),
            TOKEN_ELEVATION | TOKEN_IS_APP_CONTAINER => Value(0),
            TOKEN_INTEGRITY_LEVEL => Entry(Sid(16, &[8192]), 0x60),
            _ => {
                set_error(image, 87)?;
                return Ok(0);
            }
        };
        // An entry is a pointer to a SID and its attributes.
        let word = crate::wow::word() as usize;
        let entry = 2 * word;
        let groups = word + GROUPS.len() * entry;
        let size = match info {
            Value(_) => 4,
            Single(sid) => word + sid.len(),
            Entry(sid, _) => entry + sid.len(),
            Groups => groups + GROUPS.iter().map(|sid| sid.len()).sum::<usize>(),
        };
        let p = image.writable(len, 4)?;
        image.mem[p..p + 4].copy_from_slice(&(size as u32).to_le_bytes());
        if ptr == 0 || (cpu.gpr[9] as u32) < size as u32 {
            set_error(image, 122)?;
            return Ok(0);
        }
        let p = image.writable(ptr, size)?;
        let out = &mut image.mem[p..p + size];
        out.fill(0);
        match info {
            Value(value) => out.copy_from_slice(&value.to_le_bytes()),
            Single(sid) => sid.write(out, ptr, 0, word),
            Entry(sid, attrs) => {
                sid.write(out, ptr, 0, entry);
                out[word..word + 4].copy_from_slice(&attrs.to_le_bytes());
            }
            Groups => {
                out[..4].copy_from_slice(&(GROUPS.len() as u32).to_le_bytes());
                let mut offset = groups;
                for (i, sid) in GROUPS.iter().enumerate() {
                    let field = word + i * entry;
                    sid.write(out, ptr, field, offset);
                    let attrs = field + word;
                    out[attrs..attrs + 4].copy_from_slice(&ENABLED_GROUP.to_le_bytes());
                    offset += sid.len();
                }
            }
        }
        Ok(1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nls::invoke;

    const PROCESS: u64 = (-4i64) as u64;
    const QUERY: &str = "advapi32.dll!GetTokenInformation";

    fn check_sid(img: &Image, ptr: u64, authority: u8, parts: &[u32]) {
        let len = 8 + parts.len() * 4;
        let p = img.offset(ptr, len).unwrap();
        assert_eq!(
            &img.mem[p..p + 8],
            &[1, parts.len() as u8, 0, 0, 0, 0, 0, authority]
        );
        for (bytes, part) in img.mem[p + 8..p + len].as_chunks::<4>().0.iter().zip(parts) {
            assert_eq!(*bytes, part.to_le_bytes());
        }
    }

    #[test]
    fn computer_name_queries_stay_in_the_guest_namespace() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let count = img.stack - 512;
        let out = count - 64;
        for wide in [false, true] {
            let api = if wide {
                "kernel32.dll!GetComputerNameExW"
            } else {
                "kernel32.dll!GetComputerNameExA"
            };
            for format in 0..8 {
                let expected = if matches!(format, 2 | 6) { "" } else { "BLACK" };
                img.put32(count, 0).unwrap();
                assert_eq!(invoke(&mut img, api, &[format, 0, count]), (0, 234));
                assert_eq!(img.read32(count), Ok(expected.len() as u32 + 1));
                assert_eq!(invoke(&mut img, api, &[format, out, count]), (1, 123));
                assert_eq!(string(&img, out, wide).unwrap(), expected);
                assert_eq!(img.read32(count), Ok(expected.len() as u32));
            }
            assert_eq!(invoke(&mut img, api, &[8, out, count]), (0, 87));
        }
    }

    #[test]
    fn player_token_matches_username_owner_and_primary_group() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let len = img.stack - 256;
        let name = len - 64;
        img.put64(len, 32).unwrap();
        assert_eq!(
            invoke(&mut img, "advapi32.dll!GetUserNameW", &[name, len]),
            (1, 123)
        );
        assert_eq!(string(&img, name, true).unwrap(), "Player");
        assert_eq!(img.read64(len), Ok(7));

        let user = name - 64;
        let owner = user - 64;
        let primary = owner - 64;
        let groups = primary - 256;
        for (class, out, size) in [
            (1, user, 44),
            (4, owner, 36),
            (5, primary, 36),
            (2, groups, 196),
        ] {
            assert_eq!(
                invoke(&mut img, QUERY, &[PROCESS, class, out, size, len]),
                (1, 123)
            );
            assert_eq!(img.read64(len), Ok(size));
        }
        assert_eq!(img.read64(user), Ok(user + 16));
        assert_eq!(img.read64(user + 8), Ok(0));
        assert_eq!(img.read64(owner), Ok(owner + 8));
        assert_eq!(img.read64(primary), Ok(primary + 8));
        check_sid(&img, user + 16, 5, &[21, 1, 1, 1, 1000]);
        check_sid(&img, owner + 8, 5, &[21, 1, 1, 1, 1000]);
        check_sid(&img, primary + 8, 5, &[21, 1, 1, 1, 513]);

        assert_eq!(img.read64(groups), Ok(6));
        let mut sid = groups + 8 + 6 * 16;
        let mut entry = groups + 8;
        for (authority, parts) in [
            (1, &[0][..]),
            (2, &[0]),
            (5, &[4]),
            (5, &[11]),
            (5, &[21, 1, 1, 1, 513]),
            (5, &[32, 545]),
        ] {
            assert_eq!(img.read64(entry), Ok(sid));
            assert_eq!(img.read64(entry + 8), Ok(7));
            check_sid(&img, sid, authority, parts);
            sid += 8 + parts.len() as u64 * 4;
            entry += 16;
        }
        assert_eq!(sid, groups + img.read64(len).unwrap());
    }

    #[test]
    fn token_query_checks_guest_writes_before_copying() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let sys = System::new(&img);
        let mut cpu = Cpu::default();
        cpu.gpr[4] = img.stack - 128;
        cpu.gpr[1] = PROCESS;
        cpu.gpr[2] = 0xffff_ffff_0000_0001;
        cpu.gpr[8] = img.base;
        cpu.gpr[9] = 0xffff_ffff_0000_0000;
        let len = img.stack - 256;
        img.put64(cpu.gpr[4] + 40, len).unwrap();
        img.put64(len, 0).unwrap();
        assert_eq!(sys.token_information(&mut img, &cpu), Ok(0));
        assert_eq!(img.read64(img.teb + 0x68).unwrap() as u32, 122);
        assert_eq!(img.read64(len), Ok(44));

        cpu.gpr[9] = 44;
        assert!(sys.token_information(&mut img, &cpu).is_err());
        cpu.gpr[8] = len;
        img.put64(cpu.gpr[4] + 40, img.base).unwrap();
        assert!(sys.token_information(&mut img, &cpu).is_err());
        assert_eq!(img.read64(len), Ok(44));
    }

    #[test]
    fn query_preserves_lengths_errors_and_buffer_boundaries() {
        let mut img = crate::tests::vm(&[0xc3]).image;
        let len = img.stack - 256;
        let out = len - 257;
        let p = img.writable(out - 1, 258).unwrap();
        img.mem[p..p + 258].fill(0xcc);
        img.put64(len, u64::MAX).unwrap();
        for (token, class, error) in [(0, 0, 6), (0xfe0000, 1, 6), (PROCESS, 3, 87)] {
            assert_eq!(
                invoke(&mut img, QUERY, &[token, class, out, 256, len]),
                (0, error)
            );
            assert_eq!(img.read64(len), Ok(u64::MAX));
        }
        assert_eq!(&img.mem[p..p + 258], &[0xcc; 258]);
        for (class, size) in [
            (1, 44),
            (2, 196),
            (4, 36),
            (5, 36),
            (8, 4),
            (18, 4),
            (20, 4),
            (25, 28),
            (29, 4),
        ] {
            img.mem[p..p + 258].fill(0xcc);
            for (ptr, cap) in [(0, 0), (0, size), (out, size - 1)] {
                img.put64(len, u64::MAX).unwrap();
                assert_eq!(
                    invoke(&mut img, QUERY, &[PROCESS, class, ptr, cap, len]),
                    (0, 122)
                );
                assert_eq!(img.read64(len), Ok(0xffff_ffff_0000_0000 | size));
                assert_eq!(&img.mem[p..p + 258], &[0xcc; 258]);
            }
            img.put64(len, 0).unwrap();
            assert_eq!(
                invoke(&mut img, QUERY, &[PROCESS, class, out, 256, len]),
                (1, 123)
            );
            assert_eq!(img.read64(len), Ok(size));
            assert_eq!(img.mem[p], 0xcc);
            assert!(
                img.mem[p + 1 + size as usize..p + 258]
                    .iter()
                    .all(|&b| b == 0xcc)
            );
            match class {
                8 | 18 => assert_eq!(img.read64(out).unwrap() as u32, 1),
                20 | 29 => assert_eq!(img.read64(out).unwrap() as u32, 0),
                25 => {
                    assert_eq!(img.read64(out), Ok(out + 16));
                    assert_eq!(img.read64(out + 8), Ok(0x60));
                    check_sid(&img, out + 16, 16, &[8192]);
                }
                _ => {}
            }
        }
    }
}
