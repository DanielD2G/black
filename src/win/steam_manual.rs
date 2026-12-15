use super::*;
use std::ffi::c_void;

const MAX_BYTES: i32 = 1 << 20;

#[repr(C)]
#[derive(Default)]
pub(super) struct Message {
    pub user: i32,
    pub kind: i32,
    pub data: *const u8,
    pub size: i32,
}

pub(super) struct Native {
    pub pipe: i32,
    pub client: *mut c_void,
    pub run: unsafe extern "C" fn(*mut c_void),
    pub get: unsafe extern "C" fn(i32, *mut Message, *mut u64) -> bool,
    pub free: unsafe extern "C" fn(i32),
    pub result: unsafe extern "C" fn(i32, u64, *mut u8, i32, i32, *mut bool) -> bool,
}

pub(super) struct Dispatch {
    native: Native,
    pending: Option<u64>,
}

impl Drop for Dispatch {
    fn drop(&mut self) {
        if self.pending.is_some() {
            unsafe { (self.native.free)(self.native.pipe) };
        }
    }
}

impl Dispatch {
    pub(super) fn new(native: Native) -> Self {
        Self {
            native,
            pending: None,
        }
    }

    pub(super) fn clear(&mut self, sys: &mut System) {
        if let Some(ptr) = self.pending.take() {
            unsafe { (self.native.free)(self.native.pipe) };
            if ptr != 0 {
                sys.free(ptr);
            }
        }
    }

    fn next(&mut self, sys: &mut System, img: &mut Image, out: u64) -> Result<u64> {
        if self.pending.is_some() {
            return Err("Steam callback still outstanding".into());
        }
        // CallbackMsg_t has 20 bytes of fields followed by optional ABI padding.
        let p = img.writable(out, 20)?;
        let mut msg = Message::default();
        let mut handle = 0;
        if !unsafe { (self.native.get)(self.native.pipe, &mut msg, &mut handle) } {
            return Ok(0);
        }
        self.pending = Some(0);
        let result = self.copy_message(sys, img, p, msg);
        if result.is_err() {
            self.clear(sys);
        }
        result
    }

    fn copy_message(
        &mut self,
        sys: &mut System,
        img: &mut Image,
        p: usize,
        msg: Message,
    ) -> Result<u64> {
        let addr = if msg.size == 0 {
            0
        } else {
            if msg.data.is_null() || !(1..=MAX_BYTES).contains(&msg.size) {
                return Err("invalid Steam message".into());
            }
            let addr = sys.alloc(img, msg.size as u64)?;
            self.pending = Some(addr);
            let len = msg.size as usize;
            let data = img.writable(addr, len)?;
            let src = unsafe { std::slice::from_raw_parts(msg.data, len) };
            img.mem[data..data + len].copy_from_slice(src);
            addr
        };
        img.mem[p..p + 4].copy_from_slice(&msg.user.to_le_bytes());
        img.mem[p + 4..p + 8].copy_from_slice(&msg.kind.to_le_bytes());
        img.mem[p + 8..p + 16].copy_from_slice(&addr.to_le_bytes());
        img.mem[p + 16..p + 20].copy_from_slice(&msg.size.to_le_bytes());
        Ok(1)
    }

    fn result(&self, img: &mut Image, cpu: &Cpu) -> Result<u64> {
        let len = cpu.gpr[9] as i32;
        if !(0..=MAX_BYTES).contains(&len) {
            return Ok(0);
        }
        let stack = cpu.gpr[4].checked_add(40).ok_or("Steam result arguments")?;
        let args = img.offset(stack, 16)?;
        let kind = i32::from_le_bytes(img.mem[args..args + 4].try_into().unwrap());
        let failed_ptr = u64::from_le_bytes(img.mem[args + 8..args + 16].try_into().unwrap());
        let status = img.writable(failed_ptr, 1)?;
        let data = if len == 0 {
            std::ptr::null_mut()
        } else {
            let offset = img.writable(cpu.gpr[8], len as usize)?;
            img.mem[offset..offset + len as usize].as_mut_ptr()
        };
        let mut failed = false;
        let ok = unsafe {
            (self.native.result)(self.native.pipe, cpu.gpr[2], data, len, kind, &mut failed)
        };
        img.mem[status] = u8::from(failed);
        Ok(ok as u64)
    }

    pub(super) fn call(
        &mut self,
        sys: &mut System,
        img: &mut Image,
        cpu: &Cpu,
        op: &str,
    ) -> Result<u64> {
        if cpu.gpr[1] as i32 != self.native.pipe {
            return Err("invalid Steam dispatch pipe".into());
        }
        match op {
            "SteamAPI_ManualDispatch_RunFrame" => {
                unsafe { (self.native.run)(self.native.client) };
                Ok(0)
            }
            "SteamAPI_ManualDispatch_GetNextCallback" => self.next(sys, img, cpu.gpr[2]),
            "SteamAPI_ManualDispatch_FreeLastCallback" => {
                if self.pending.is_none() {
                    return Err("no Steam callback outstanding".into());
                }
                self.clear(sys);
                Ok(0)
            }
            "SteamAPI_ManualDispatch_GetAPICallResult" => self.result(img, cpu),
            _ => Err("unknown Steam dispatch operation".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const NEXT: &str = "SteamAPI_ManualDispatch_GetNextCallback";
    const FREE: &str = "SteamAPI_ManualDispatch_FreeLastCallback";
    const RESULT: &str = "SteamAPI_ManualDispatch_GetAPICallResult";
    const PIPE: i32 = 41;
    static DATA: [u8; 3] = [7, 0, 9];

    #[derive(Default)]
    struct Probe {
        message: Option<Message>,
        frames: usize,
        polls: usize,
        freed: usize,
        results: usize,
    }

    thread_local! { static STATE: RefCell<Probe> = RefCell::default(); }

    unsafe extern "C" fn run(_: *mut c_void) {
        STATE.with_borrow_mut(|p| p.frames += 1);
    }

    unsafe extern "C" fn get(pipe: i32, msg: *mut Message, _: *mut u64) -> bool {
        STATE.with_borrow_mut(|p| {
            p.polls += 1;
            if pipe == PIPE
                && let Some(value) = p.message.take()
            {
                unsafe { msg.write(value) };
                return true;
            }
            false
        })
    }

    unsafe extern "C" fn free(pipe: i32) {
        STATE.with_borrow_mut(|p| p.freed += usize::from(pipe == PIPE));
    }

    unsafe extern "C" fn result(
        pipe: i32,
        handle: u64,
        data: *mut u8,
        len: i32,
        kind: i32,
        failed: *mut bool,
    ) -> bool {
        STATE.with_borrow_mut(|p| p.results += 1);
        if pipe != PIPE || handle != 0x0001_0000_0001 || len != 3 || data.is_null() {
            return false;
        }
        unsafe {
            failed.write(kind == 102);
            data.copy_from_nonoverlapping(DATA.as_ptr(), DATA.len());
        }
        true
    }

    fn setup() -> (Dispatch, System, Image, Cpu) {
        STATE.replace(Probe::default());
        let img = crate::tests::vm(&[0xc3]).image;
        let mut cpu = Cpu::default();
        cpu.gpr[1] = PIPE as u64;
        cpu.gpr[2] = img.stack - 128;
        cpu.gpr[4] = img.stack - 1024;
        let dispatch = Dispatch::new(Native {
            pipe: PIPE,
            client: std::ptr::null_mut(),
            run,
            get,
            free,
            result,
        });
        (dispatch, System::new(&img), img, cpu)
    }

    fn enqueue(data: *const u8, size: i32) {
        STATE.with_borrow_mut(|p| {
            p.message = Some(Message {
                user: 18,
                kind: 125,
                data,
                size,
            })
        });
    }

    #[test]
    fn empty_queue_has_no_guest_allocation_or_write() {
        let (mut d, mut sys, mut img, mut cpu) = setup();
        let out = cpu.gpr[2];
        img.put64(out, 99).unwrap();
        let heap = sys.heap;
        assert_eq!(
            d.call(&mut sys, &mut img, &cpu, "SteamAPI_ManualDispatch_RunFrame"),
            Ok(0)
        );
        for _ in 0..1024 {
            assert_eq!(d.call(&mut sys, &mut img, &cpu, NEXT), Ok(0));
        }
        assert_eq!(img.read64(out), Ok(99));
        assert_eq!(sys.heap, heap);
        cpu.gpr[1] += 1;
        assert!(d.call(&mut sys, &mut img, &cpu, NEXT).is_err());
        cpu.gpr[1] -= 1;
        cpu.gpr[2] = u64::MAX;
        assert!(d.call(&mut sys, &mut img, &cpu, NEXT).is_err());
        STATE.with_borrow(|p| assert_eq!((p.frames, p.polls, p.freed), (1, 1024, 0)));
    }

    #[test]
    fn payload_is_owned_until_explicit_release_or_shutdown() {
        let (mut d, mut sys, mut img, cpu) = setup();
        let out = cpu.gpr[2];
        img.put64(out + 16, u64::MAX).unwrap();
        enqueue(DATA.as_ptr(), 3);
        assert_eq!(d.call(&mut sys, &mut img, &cpu, NEXT), Ok(1));
        assert_eq!(img.read64(out), Ok(125 << 32 | 18));
        let payload = img.read64(out + 8).unwrap();
        assert_eq!(sys.allocations.get(&payload), Some(&3));
        assert_eq!(img.read64(out + 16), Ok(0xffff_ffff_0000_0003));
        let offset = img.offset(payload, DATA.len()).unwrap();
        assert_eq!(&img.mem[offset..offset + DATA.len()], &DATA);
        assert!(d.call(&mut sys, &mut img, &cpu, NEXT).is_err());
        STATE.with_borrow(|p| assert_eq!((p.polls, p.freed), (1, 0)));
        assert_eq!(d.call(&mut sys, &mut img, &cpu, FREE), Ok(0));
        assert!(!sys.allocations.contains_key(&payload));
        assert!(d.call(&mut sys, &mut img, &cpu, FREE).is_err());
        enqueue(DATA.as_ptr(), 3);
        assert_eq!(d.call(&mut sys, &mut img, &cpu, NEXT), Ok(1));
        assert_eq!(img.read64(out + 8), Ok(payload));
        d.clear(&mut sys);
        assert!(!sys.allocations.contains_key(&payload));
        enqueue(std::ptr::null(), 0);
        assert_eq!(d.call(&mut sys, &mut img, &cpu, NEXT), Ok(1));
        assert_eq!(img.read64(out + 8), Ok(0));
        drop(d);
        STATE.with_borrow(|p| assert_eq!(p.freed, 3));
    }

    #[test]
    fn malformed_messages_release_native_buffers() {
        let (mut d, mut sys, mut img, cpu) = setup();
        for (ptr, size) in [
            (std::ptr::null(), 1),
            (DATA.as_ptr(), -1),
            (DATA.as_ptr(), MAX_BYTES + 1),
        ] {
            enqueue(ptr, size);
            assert!(d.call(&mut sys, &mut img, &cpu, NEXT).is_err());
        }
        drop(d);
        STATE.with_borrow(|p| assert_eq!((p.polls, p.freed), (3, 3)));
    }

    #[test]
    fn call_result_checks_win64_stack_and_reports_native_failure() {
        let (mut d, mut sys, mut img, mut cpu) = setup();
        let sp = cpu.gpr[4];
        let status = sp + 80;
        let dst = sp + 112;
        cpu.gpr[2] = 0x0001_0000_0001;
        cpu.gpr[8] = dst;
        cpu.gpr[9] = 3;
        img.put64(sp + 48, status).unwrap();
        img.put64(dst, u64::MAX).unwrap();
        for (kind, expected) in [(102, 1), (101, 0)] {
            img.put64(sp + 40, kind).unwrap();
            assert_eq!(d.call(&mut sys, &mut img, &cpu, RESULT), Ok(1));
            assert_eq!(img.read64(status), Ok(expected));
            assert_eq!(img.read64(dst), Ok(0xffff_ffff_ff09_0007));
        }
        cpu.gpr[2] = 1;
        assert_eq!(d.call(&mut sys, &mut img, &cpu, RESULT), Ok(0));
        cpu.gpr[9] = u64::MAX;
        assert_eq!(d.call(&mut sys, &mut img, &cpu, RESULT), Ok(0));
        cpu.gpr[9] = 3;
        img.put64(sp + 48, u64::MAX).unwrap();
        assert!(d.call(&mut sys, &mut img, &cpu, RESULT).is_err());
        STATE.with_borrow(|p| assert_eq!(p.results, 3));
    }
}
