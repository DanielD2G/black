use crate::pe::IMPORTS;

// Two x64 threads alternate auto-reset events. A missed wake traps or trips
// the scheduler's deadlock check. The round count excludes VM construction.
#[test]
fn x64_event_round_trips() {
    let mut code = vec![0x48, 0x83, 0xec, 0x38];
    fn call(code: &mut Vec<u8>, index: u64) {
        code.extend([0x48, 0xb8]);
        code.extend((IMPORTS + index * 16).to_le_bytes());
        code.extend([0xff, 0xd0]);
    }
    for _ in 0..2 {
        code.extend([0x31, 0xc9, 0x31, 0xd2, 0x45, 0x31, 0xc0, 0x45, 0x31, 0xc9]);
        call(&mut code, 3);
    }
    let rounds = 2048u32;
    code.extend([0x31, 0xc9, 0x31, 0xd2, 0x45, 0x31, 0xc9]);
    code.extend([0x48, 0x89, 0x4c, 0x24, 32, 0x48, 0x89, 0x4c, 0x24, 40]);
    code.extend([0x4c, 0x8d, 0x05, 0, 0, 0, 0]); // lea r8,[rip + child]
    let at = code.len();
    call(&mut code, 0);
    code.extend([0x48, 0x89, 0xc3]);
    for child in [false, true] {
        if child {
            let distance = code.len() - at;
            code[at - 4..at].copy_from_slice(&(distance as u32).to_le_bytes());
            code.extend([0x48, 0x83, 0xec, 0x38]);
        }
        code.push(0xbe);
        code.extend(rounds.to_le_bytes());
        let start = code.len();
        for wait in [child, !child] {
            code.push(0xb9);
            code.extend((0x10000u32 + 4 * u32::from(child != wait)).to_le_bytes());
            if wait {
                code.extend([0xba, 255, 255, 255, 255]);
            }
            call(&mut code, if wait { 1 } else { 2 });
            code.extend([0x85, 0xc0, if wait { 0x74 } else { 0x75 }, 2, 0x0f, 0x0b]);
        }
        code.extend([
            0xff,
            0xce,
            0x75,
            (start as i32 - code.len() as i32 - 4) as u8,
        ]);
        if !child {
            code.extend([0x48, 0x89, 0xd9, 0xba, 255, 255, 255, 255]);
            call(&mut code, 1);
        }
        code.push(0xb8);
        code.extend(rounds.to_le_bytes());
        code.extend([0x48, 0x83, 0xc4, 0x38, 0xc3]);
    }
    let mut vm = crate::tests::vm(&code);
    vm.limit = 1_000_000;
    for (i, op) in [
        "CreateThread",
        "WaitForSingleObject",
        "SetEvent",
        "CreateEventW",
    ]
    .into_iter()
    .enumerate()
    {
        vm.image
            .imports
            .insert(IMPORTS + 16 * i as u64, format!("kernel32.dll!{op}").into());
    }
    let start = std::time::Instant::now();
    assert_eq!(vm.run(), Ok(rounds as u64));
    eprintln!(
        "rounds={rounds} elapsed_us={} calls={}",
        start.elapsed().as_micros(),
        vm.calls
    );
    assert_eq!(vm.calls, 4 * u64::from(rounds) + 4);
}
