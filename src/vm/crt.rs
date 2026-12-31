use super::*;

pub(super) struct Math {
    name: &'static str,
    x: f64,
    y: f64,
    single: bool,
    errno: u32,
}

impl Math {
    pub(super) fn capture(op: &str, cpu: &Cpu, img: &Image) -> Result<Option<Self>> {
        let single = op.ends_with('f');
        let op = op.strip_suffix('f').unwrap_or(op);
        let Some(name) = [
            "sqrt", "asin", "acos", "log", "log2", "log10", "pow", "exp", "exp2", "sinh", "cosh",
            "fmod", "ldexp", "tan", "sin", "cos",
        ]
        .into_iter()
        .find(|&n| n == op) else {
            return Ok(None);
        };
        let read = |i: usize| {
            if single {
                f32::from_bits(cpu.ymm[i][0] as u32) as f64
            } else {
                f64::from_bits(cpu.ymm[i][0])
            }
        };
        let y = match name {
            "ldexp" => cpu.gpr[2] as i32 as f64,
            "pow" | "fmod" => read(1),
            _ => 0.0,
        };
        Ok(Some(Self {
            name,
            x: read(0),
            y,
            single,
            errno: img.read64(img.teb + 0x6050)? as u32,
        }))
    }
    fn kind(&self, z: f64) -> Option<u64> {
        if self.x.is_nan() || self.y.is_nan() {
            return None;
        }
        if z.is_nan() {
            return Some(1);
        }
        if !self.x.is_finite() || !self.y.is_finite() {
            return None;
        }
        if z.is_infinite() {
            return Some(
                if self.x == 0.0 && matches!(self.name, "log" | "log10" | "log2" | "pow") {
                    2
                } else {
                    3
                },
            );
        }
        if z == 0.0 && self.x != 0.0 && matches!(self.name, "exp" | "exp2" | "pow" | "ldexp") {
            return Some(4);
        }
        None
    }
}

impl Vm<'_> {
    fn crt_frame(&self, size: u64) -> Result<u64> {
        if self.depth >= 16 {
            return Err("CRT callback nesting limit".into());
        }
        let frame = (self.cpu.gpr[4] & !15)
            .checked_sub(size)
            .ok_or("CRT callback stack")?;
        if frame < self.image.read64(self.image.teb + 16)?
            || self.cpu.gpr[4] > self.image.read64(self.image.teb + 8)?
        {
            return Err("CRT callback outside guest stack".into());
        }
        self.image.writable(frame, size as usize)?;
        Ok(frame)
    }

    fn crt_callback(&mut self, frame: u64, callback: u64, arg: u64) -> Result<u32> {
        self.image.callable(callback)?;
        self.image.put64(frame, RETURN)?;
        self.image.put64(frame + 40, 0)?;
        let sp = self.cpu.gpr[4];
        self.cpu.gpr[4] = frame;
        self.cpu.gpr[1] = arg;
        self.cpu.gpr[2] = 0;
        self.cpu.gpr[8] = 0;
        self.cpu.gpr[9] = 0;
        self.ip = callback;
        self.depth += 1;
        let result = self.dispatch();
        self.depth -= 1;
        self.cpu.gpr[4] = sp;
        result.map(|v| v as u32)
    }

    fn crt_stop(&mut self, code: u32) -> Result<()> {
        self.sys.termination = Some(code);
        Err("guest CRT termination".into())
    }

    pub(super) fn crt_control(&mut self, op: &str) -> Result<()> {
        match op {
            "_callnewh" => {
                let handler = self.sys.new_handler;
                let retry = handler != 0
                    && self.crt_callback(self.crt_frame(56)?, handler, self.cpu.gpr[1])? != 0;
                self.cpu.gpr[0] = u64::from(retry);
            }
            "abort" | "terminate" | "__std_terminate" => {
                self.gives_up(op);
                if op != "abort" {
                    let handler = self.sys.crt_handlers(self.image.teb)?.terminate;
                    if handler != 0 {
                        self.crt_callback(self.crt_frame(56)?, handler, 0)?;
                    }
                }
                match self.sys.sigabrt {
                    0 => return self.crt_stop(3),
                    1 => {}
                    handler => {
                        self.sys.sigabrt = 0;
                        self.crt_callback(self.crt_frame(56)?, handler, 22)?;
                    }
                }
                return self.crt_stop(if self.sys.abort_behavior & 2 != 0 {
                    0xc0000409
                } else {
                    3
                });
            }
            "_invalid_parameter_noinfo" | "_invalid_parameter_noinfo_noreturn" => {
                let local = self.sys.crt_handlers(self.image.teb)?.invalid;
                let handler = if local != 0 {
                    local
                } else {
                    self.sys.invalid_handler
                };
                if handler == 0 {
                    self.gives_up("code=0xc0000417");
                    return Err("guest exception 0xc0000417 (invalid CRT parameter)".into());
                }
                self.crt_callback(self.crt_frame(56)?, handler, 0)?;
                if op.ends_with("_noreturn") {
                    self.gives_up("code=0xc0000417");
                    return self.crt_stop(0xc0000417);
                }
            }
            _ => unreachable!(),
        }
        self.cpu.gpr[4] += 8;
        Ok(())
    }

    pub(super) fn crt_math(&mut self, m: Math) -> Result<()> {
        let bits = self.cpu.ymm[0][0];
        let z = if m.single {
            f32::from_bits(bits as u32) as f64
        } else {
            f64::from_bits(bits)
        };
        let Some(kind) = m.kind(z) else { return Ok(()) };
        let frame = self.crt_frame(120)?;
        let rec = frame + 48;
        let name = rec + 40;
        let p = self.image.writable(name, 16)?;
        self.image.mem[p..p + 16].fill(0);
        self.image.mem[p..p + m.name.len()].copy_from_slice(m.name.as_bytes());
        if m.single {
            self.image.mem[p + m.name.len()] = b'f'
        }
        for (i, value) in [kind, name, m.x.to_bits(), m.y.to_bits(), z.to_bits()]
            .into_iter()
            .enumerate()
        {
            self.image.put64(rec + i as u64 * 8, value)?;
        }
        let errno = self.image.teb + 0x6050;
        if m.name == "ldexp" {
            let p = self.image.writable(errno, 4)?;
            self.image.mem[p..p + 4].copy_from_slice(&m.errno.to_le_bytes());
        }
        let handled = self.crt_callback(frame, self.sys.math_handler, rec)?;
        if handled == 0 && kind != 4 {
            let p = self.image.writable(errno, 4)?;
            self.image.mem[p..p + 4]
                .copy_from_slice(&(if kind == 1 { 33u32 } else { 34 }).to_le_bytes());
        }
        let value = self.image.read64(rec + 32)?;
        self.cpu.ymm[0][0] = if m.single {
            (f64::from_bits(value) as f32).to_bits() as u64
        } else {
            value
        };
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::vm;

    fn import(v: &mut Vm<'_>, name: &str) -> u64 {
        v.cpu.gpr[4] = v.image.stack - 64;
        v.sys
            .call(name, &mut v.cpu, &mut v.image, false, b"")
            .unwrap();
        v.cpu.gpr[0]
    }

    #[test]
    fn classifies_without_quieting_guest_nans_or_flushing_subnormals() {
        let mut v = vm(&[0xc3]);
        for (x, y, expected) in [
            (0u64, 0u32, 0i16),
            (1, 1, -2),
            (0xfffffffffffff, 0x7fffff, -2),
            (0x10000000000000, 0x800000, -1),
            (0x7ff0000000000000, 0x7f800000, 1),
            (0x7ff0000000000001, 0x7f800001, 2),
            (0x7fffffffffffffff, 0x7fffffff, 2),
        ] {
            for sign in [0, 1u64 << 63] {
                for (name, bits) in [
                    ("api-ms-win-crt-math-l1-1-0.dll!_dclass", x | sign),
                    ("ucrtbase.dll!_ldclass", x | sign),
                    (
                        "ucrtbase.dll!_fdclass",
                        u64::from(y) | (sign >> 32) | 0x5555000000000000,
                    ),
                ] {
                    v.cpu.ymm[0] = [bits, 2, 3, 4];
                    assert_eq!(import(&mut v, name) as i16, expected);
                    assert_eq!(v.cpu.ymm[0], [bits, 2, 3, 4]);
                }
            }
        }
    }

    #[test]
    fn signal_returns_previous_disposition_in_the_right_scope() {
        let mut v = vm(&[0xc3]);
        let main = v.image.teb;
        let other = main + 0x10000;
        v.sys.enter_tls(other);
        let mut register = |teb, number, handler| {
            v.image.teb = teb;
            v.cpu.gpr[1] = number;
            v.cpu.gpr[2] = handler;
            import(&mut v, "api-ms-win-crt-runtime-l1-1-0.dll!signal")
        };
        for n in [2, 15, 21, 22] {
            assert_eq!(register(main, n, 1), 0);
            assert_eq!(register(other, n, 0), 1);
        }
        for n in [4, 8, 11] {
            assert_eq!(register(main, n, 1), 0);
            assert_eq!(register(other, n, 0), 0);
            assert_eq!(register(main, n, 0), 1);
        }
        assert_eq!(register(main, 6, 1), 0);
        assert_eq!(register(main, 22, 0), 1);
        assert_eq!(register(main, 9, 1), u64::MAX);
        assert_eq!(v.image.read32(main + 0x6050), Ok(22));
    }

    #[test]
    fn global_count_is_writable_while_local_handlers_expire_with_the_thread() {
        let mut v = vm(&[0xc3]);
        let slot = import(&mut v, "ucrtbase.dll!__sys_nerr");
        assert_eq!(v.image.read64(slot).unwrap() as u32, 43);
        v.image.put64(slot, 17).unwrap();
        let main = v.image.teb;
        v.sys.crt_handlers(main).unwrap().invalid = 1;
        let other = main + 0x10000;
        v.sys.enter_tls(other);
        v.image.teb = other;
        assert_eq!(
            import(&mut v, "api-ms-win-crt-runtime-l1-1-0.dll!__sys_nerr"),
            slot
        );
        assert_eq!(v.image.read64(slot), Ok(17));
        assert_eq!(v.sys.crt_handlers(other).unwrap().invalid, 0);
        v.sys.crt_handlers(other).unwrap().terminate = 2;
        v.sys.exit_tls(other);
        v.sys.enter_tls(other);
        assert_eq!(v.sys.crt_handlers(other).unwrap().terminate, 0);
        assert_eq!(v.sys.crt_handlers(main).unwrap().invalid, 1);
    }

    #[test]
    fn bad_callback_and_bounded_recursion_do_not_request_termination() {
        let mut v = vm(&[0xc3]);
        let sp = v.image.stack - 64;
        v.cpu.gpr[4] = sp;
        v.sys.new_handler = 123;
        assert!(
            v.crt_control("_callnewh")
                .unwrap_err()
                .contains("non-executable")
        );
        v.sys.new_handler = v.image.entry;
        v.depth = 16;
        assert!(v.crt_control("_callnewh").unwrap_err().contains("nesting"));
        assert_eq!(v.cpu.gpr[4], sp);
        v.depth = 0;
        v.cpu.gpr[4] = v.image.read64(v.image.teb + 16).unwrap();
        assert!(v.crt_control("_callnewh").unwrap_err().contains("stack"));
        assert_eq!(v.sys.termination, None);
    }

    #[test]
    fn returned_abort_handler_respects_reportfault_and_resets_itself() {
        for (setting, expected) in [(0, 3), (2, 0xc0000409)] {
            let mut v = vm(&[0xc3]);
            v.cpu.gpr[4] = v.image.stack - 64;
            v.sys.sigabrt = v.image.entry;
            v.sys.abort_behavior = setting;
            assert!(v.crt_control("abort").is_err());
            assert_eq!(v.sys.termination, Some(expected));
            assert_eq!(v.sys.sigabrt, 0);
            assert_eq!(v.depth, 0);
        }
    }
}
