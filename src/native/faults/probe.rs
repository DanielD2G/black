use super::*;
use crate::native::{Invocation, Pages};
use crate::pe::{
    Result,
    arena::{Arena, page_size},
};

fn exercise(fatal: bool) -> Result<String> {
    const IP: u64 = 0x140001000;
    const ADDRESS: u64 = 0x10000;
    let (_arena, memory, bits) = Arena::probe()?;
    let mut pages = Pages::new();
    let code = pages.publish(&[
        0xf940000c, // ldr x12, [x0]
        0xf86c6b65, // ldr x5, [x27, x12] (uncommitted guest page)
        0xd65f03c0,
    ])?;
    #[cfg(all(target_os = "android", feature = "apk"))]
    let backing = {
        let mapping = code.page.mapping.as_ref().unwrap();
        mapping.verify_aliases()?;
        mapping.backing
    };
    #[cfg(not(all(target_os = "android", feature = "apk")))]
    let backing = "test";
    let load = code.entry_with_ip(
        IP,
        0,
        vec![FaultSite {
            word: 1,
            ip: IP,
            completed: 0,
            stack: 0,
        }],
        2,
    );
    let mut cpu = Cpu::default();
    cpu.gpr[0] = ADDRESS;
    let table = Dispatch::new();
    let mut enter = |entry: &crate::native::Native| {
        let call = Invocation {
            #[cfg(target_os = "macos")]
            stores: ptr::null(),
            entry: entry.ptr.as_ptr() as usize,
            target: 0,
            cpu: &mut cpu,
            memory,
            table: &*table,
            victims: ptr::null(),
            tid: 7,
        };
        let next = unsafe { call.run() };
        (next, cpu.trap, cpu.fault_address)
    };
    if enter(&load) != (IP, 1, ADDRESS) {
        return Err("incorrect JIT fault recovery".into());
    }
    let mut alt: libc::stack_t = unsafe { std::mem::zeroed() };
    let sp = thread::current().observed.load(SeqCst);
    let start = alt_address(unsafe {
        if libc::sigaltstack(ptr::null(), &mut alt) != 0 || alt.ss_flags & libc::SS_DISABLE != 0 {
            return Err("missing altstack".into());
        }
        alt.ss_sp.addr()
    });
    if alt_address(sp).wrapping_sub(start) >= alt.ss_size {
        return Err("signal did not run on altstack".into());
    }
    if fatal {
        #[cfg(any(test, feature = "lab"))]
        {
            let illegal = pages
                .publish(&[0, 0xd65f03c0])?
                .entry_with_ip(IP + 4, 0, vec![], 1);
            enter(&illegal);
        }
        return Err("fatal probe unavailable or returned".into());
    }
    Ok(format!(
        "page={} guest_bits={bits} jit={backing} wx=dual fault=ok altstack=ok",
        page_size()
    ))
}

fn alt_address(addr: usize) -> usize {
    // A preexisting ART stack can carry a host allocation tag.
    addr & 0x00ff_ffff_ffff_ffff
}

#[cfg(all(target_os = "android", feature = "apk"))]
#[unsafe(no_mangle)]
unsafe extern "C" fn black_native_probe(
    out: *mut libc::c_char,
    capacity: usize,
    fatal: i32,
) -> i32 {
    if out.is_null() || capacity == 0 {
        return -1;
    }
    let report = std::thread::Builder::new()
        .name("black-native".into())
        .spawn(move || exercise(fatal != 0))
        .map_err(|e| e.to_string())
        .and_then(|child| {
            child
                .join()
                .unwrap_or_else(|_| Err("native probe panicked".into()))
        });
    let (status, text) = match report {
        Ok(message) => (0, message),
        Err(error) => (1, error),
    };
    let len = text.floor_char_boundary((capacity - 1).min(text.len()));
    unsafe {
        ptr::copy_nonoverlapping(text.as_ptr(), out.cast(), len);
        *out.add(len) = 0;
    }
    status
}

#[test]
fn fresh_pthread_recovers_on_its_own_altstack() {
    let report = std::thread::spawn(|| exercise(false))
        .join()
        .unwrap()
        .unwrap();
    assert!(report.ends_with("fault=ok altstack=ok"));
}

#[cfg(target_os = "macos")]
#[test]
fn fatal_block_logs_and_forwards_to_previous_action() {
    use std::os::fd::AsRawFd;
    const CHILD: &str = "BLACK_TEST_FATAL_PROBE";
    if std::env::var_os(CHILD).is_some() {
        extern "C" fn prior(sig: i32) {
            unsafe { libc::_exit(100 + sig) };
        }
        unsafe { libc::signal(libc::SIGILL, prior as *const () as usize) };
        crash::black_crash_fd(std::io::stdout().as_raw_fd());
        let _ = exercise(true);
        panic!("fatal probe returned");
    }
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .arg("--exact")
        .arg("native::faults::probe::fatal_block_logs_and_forwards_to_previous_action")
        .env(CHILD, "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(100 + libc::SIGILL), "{output:?}");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(stderr.contains("Black fatal sig=4 tid="), "{stderr:?}");
    assert!(
        stderr.contains("guest_tid=7 ip=0x140001004 block=0x"),
        "{stderr:?}"
    );
    assert!(String::from_utf8(output.stdout).unwrap().contains(&stderr));
}
