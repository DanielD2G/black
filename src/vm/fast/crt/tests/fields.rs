use super::*;

const SCAN: &str = "ucrtbase.dll!__stdio_common_vsscanf";

// Any order of directives on text that is made of the same few characters.
// The results may lie on each other, on the text or on their own addresses.
#[test]
fn fields_leave_what_the_dispatcher_does() {
    const PARTS: [&str; 26] = [
        "%s",
        "%3s",
        "%*s",
        "%c",
        "%2c",
        "%*c",
        "%[a-c]",
        "%[^,]",
        "%*[^ ]",
        "%4[^]x]",
        "%[]a]",
        "%[c-a1-3]",
        "%2[ -~]",
        "%d",
        "%u",
        "%x",
        "%i",
        "%2d",
        "%*d",
        "%o",
        "%f",
        " ",
        ",",
        "a",
        "1",
        "%hd",
    ];
    const SIZE: usize = 1024;
    let mut vm = crate::tests::vm(&[0xc3]);
    vm.cpu.fast = context(&mut vm.image);
    let sp = vm.image.stack - 2048;
    let area = vm.image.offset(sp, SIZE).unwrap();
    let [text, format, args, out] = [sp + 64, sp + 128, sp + 256, sp + 640];
    vm.cpu.gpr[4] = sp;
    vm.cpu.gpr[2] = text;
    vm.cpu.gpr[9] = format;
    let scan = utility::resolve("ucrtbase.dll", "__stdio_common_vsscanf").unwrap();
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut random = |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 8) % n
    };
    let (mut native, mut strings, mut secure) = (0, 0, 0);
    for _ in 0..200_000 {
        vm.image.mem[area..area + SIZE].fill(0xa5);
        let mut put = |at: u64, bytes: &[u8]| {
            let p = area + (at - sp) as usize;
            vm.image.mem[p..p + bytes.len()].copy_from_slice(bytes);
        };
        put(sp + 48, &args.to_le_bytes());
        for i in 0..random(32) {
            put(text + i, &[b"ab c,]x12-0\t%"[random(13) as usize], 0]);
        }
        if random(16) == 0 {
            put(text, &[0]);
        }
        let options = random(2);
        let (mut at, mut slot, mut written) = (format, args, 0);
        for i in 0..1 + random(5) {
            let part = PARTS[random(PARTS.len() as u64) as usize];
            put(at, part.as_bytes());
            at += part.len() as u64;
            if !part.starts_with('%') || part.contains('*') {
                continue;
            }
            let place = match random(40) {
                0 => text + random(40),
                1 => args + random(80),
                2 => out + random(64),
                3 => u64::MAX - random(8),
                _ => out + 64 * i,
            };
            put(slot, &place.to_le_bytes());
            slot += 8;
            let string = part.ends_with(['s', 'c', ']']);
            if string && options == 1 {
                put(slot, &(0xffff_0000_0000 + random(40)).to_le_bytes());
                slot += 8;
            }
            written += u64::from(string);
        }
        put(at, &[0]);
        vm.cpu.gpr[1] = options;
        vm.cpu.gpr[8] = match random(4) {
            0 => random(32),
            _ => u64::MAX,
        };
        let before = vm.image.mem[area..area + SIZE].to_vec();
        let asked = vm.cpu.clone();
        if scan(&mut vm.cpu) != 0 {
            assert_eq!(vm.cpu, asked);
            assert!(vm.image.mem[area..area + SIZE] == before);
            continue;
        }
        let after = vm.image.mem[area..area + SIZE].to_vec();
        vm.image.mem[area..area + SIZE].copy_from_slice(&before);
        let mut slow = asked.clone();
        let show = |at: u64| {
            let bytes = &before[(at - sp) as usize..];
            String::from_utf8_lossy(&bytes[..bytes.iter().position(|&x| x == 0).unwrap_or(0)])
                .into_owned()
        };
        let call = format!(
            "{:?} {:?} {options} {}",
            show(text),
            show(format),
            asked.gpr[8]
        );
        (vm.sys)
            .call(SCAN, &mut slow, &mut vm.image, false, &[])
            .unwrap();
        assert_eq!(vm.cpu.gpr[0], slow.gpr[0], "{call}");
        assert!(vm.image.mem[area..area + SIZE] == after, "{call}");
        native += 1;
        let done = vm.cpu.gpr[0] as u32 as i32;
        strings += u32::from(done > 1 && written != 0);
        secure += u32::from(done > 1 && written != 0 && options == 1);
    }
    assert!(
        native > 100_000 && strings > 10_000 && secure > 5000,
        "{native} {strings} {secure}"
    );
}
