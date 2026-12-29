use super::forward::{FRONT, Fixture, VALUE, dll, load, program};
use super::*;

const ERROR_NOT_ENOUGH_MEMORY: u32 = 8;

fn last_error(vm: &Vm) -> u32 {
    vm.image.read64(vm.image.teb + 0x68).unwrap() as u32
}

#[test]
fn many_libraries_fit_and_the_program_learns_when_no_more_do() {
    const MOST: u64 = 256;
    let names: Vec<_> = (0..=MOST).map(|i| format!("lib{i}.dll")).collect();
    let base = |i: u64| FRONT + i * 0x10000;
    let files: Vec<_> = (names.iter().zip(0..))
        .map(|(name, i)| (name.as_str(), dll(base(i), "")))
        .collect();
    let (_files, mut vm) = Fixture::new(&program(true), &files);
    vm.limit = u64::MAX;
    for i in 0..MOST {
        assert_eq!(load(&mut vm, &names[i as usize]), base(i));
    }
    for i in 0..MOST {
        assert_eq!(vm.invoke(base(i) + VALUE), Ok(42));
    }
    assert_eq!(load(&mut vm, &names[MOST as usize]), 0);
    assert_eq!(last_error(&vm), ERROR_NOT_ENOUGH_MEMORY);
    // Those that are there can still be asked for.
    assert_eq!(load(&mut vm, &names[60]), base(60));
}

#[test]
fn a_library_that_is_too_large_is_refused_or_named() {
    for dynamic in [true, false] {
        let (files, mut vm) = Fixture::new(&program(dynamic), &[("front.dll", dll(FRONT, ""))]);
        let path = files.0.join("front.dll");
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_len(385 << 20).unwrap();
        if dynamic {
            assert_eq!(load(&mut vm, "front.dll"), 0);
            assert_eq!(last_error(&vm), ERROR_NOT_ENOUGH_MEMORY);
        } else {
            // The program cannot go on without this one.
            let error = vm.invoke(vm.image.entry).unwrap_err();
            assert!(error.to_lowercase().contains("front.dll"), "{error}");
        }
    }
}
