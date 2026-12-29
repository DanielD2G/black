use super::*;

const DEBUG_NAME_W: u128 = 0x41b7a9f2ca70668542c8921f4cca5fd8;

enum Value {
    Bytes(Box<[u8]>),
    Interface(u64),
}

type Objects = BTreeMap<u64, BTreeMap<u128, Value>>;

#[derive(Default)]
pub(in crate::win) struct Data(std::sync::Mutex<Objects>);

impl Data {
    fn objects(&self) -> std::sync::MutexGuard<'_, Objects> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Whether one of these objects holds another as its private data.
    pub(super) fn hold_others(&self, objects: &mut dyn Iterator<Item = u64>) -> bool {
        let all = self.objects();
        objects
            .filter_map(|object| all.get(&object))
            .any(|values| values.values().any(|v| matches!(v, Value::Interface(_))))
    }

    // Changing a private interface can run AddRef or Release. Only the
    // dispatcher may do that, and never with the table locked.
    pub(in crate::win) fn name(&self, cpu: &Cpu) -> Option<u64> {
        let [object, ptr] = [cpu.gpr[1], cpu.gpr[2]];
        let name = if ptr == 0 {
            None
        } else {
            let mut len = 0;
            loop {
                let p = cpu.fast.read(ptr.checked_add(len)?, 2)?;
                len += 2;
                if unsafe { p.cast::<u16>().read_unaligned() } == 0 {
                    break;
                }
                if len == 65536 {
                    return None;
                }
            }
            let p = cpu.fast.read(ptr, len as usize)?;
            Some(unsafe { std::slice::from_raw_parts(p, len as usize) })
        };
        let mut objects = self.objects();
        let values = if name.is_some() {
            objects.entry(object).or_default()
        } else if let Some(values) = objects.get_mut(&object) {
            values
        } else {
            return Some(1);
        };
        if matches!(values.get(&DEBUG_NAME_W), Some(Value::Interface(_))) {
            return None;
        }
        if let Some(name) = name {
            values.insert(DEBUG_NAME_W, Value::Bytes(name.into()));
            Some(0)
        } else {
            Some(u64::from(values.remove(&DEBUG_NAME_W).is_none()))
        }
    }

    pub(in crate::win) fn get(&self, cpu: &Cpu) -> Option<u64> {
        let [object, tag, size, dst] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        if tag == 0 || size == 0 {
            return Some(INVALID_ARG);
        }
        let tag = unsafe { cpu.fast.read(tag, 16)?.cast::<u128>().read_unaligned() };
        let size = cpu.fast.write(size, 4)?.cast::<u32>();
        let objects = self.objects();
        let bytes = match objects.get(&object).and_then(|v| v.get(&tag)) {
            Some(Value::Interface(_)) => return None,
            Some(Value::Bytes(bytes)) => bytes,
            None => {
                unsafe { size.write_unaligned(0) };
                return Some(NOT_FOUND);
            }
        };
        let short = dst != 0 && unsafe { size.read_unaligned() } < bytes.len() as u32;
        let out = if dst != 0 && !short {
            Some(cpu.fast.write(dst, bytes.len())?)
        } else {
            None
        };
        unsafe {
            size.write_unaligned(bytes.len() as u32);
            if let Some(out) = out {
                out.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
            }
        }
        Some(if short { MORE_DATA } else { 0 })
    }
}

impl System {
    fn graphics_ref(&mut self, img: &mut Image, ptr: u64, method: &str) -> Result<bool> {
        let mut cpu = Cpu::default();
        cpu.gpr[1] = ptr;
        if self.dxgi.lookup(ptr).is_some() {
            self.dxgi_call(method, &cpu, img)?;
        } else if self.gpu12.owns_object12(ptr) {
            self.d3d12(method, &cpu, img)?;
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    pub(in crate::win) fn clear_graphics_data(
        &mut self,
        img: &mut Image,
        object: u64,
    ) -> Result<()> {
        let removed = self.dxgi.private.objects().remove(&object);
        if let Some(values) = removed {
            for value in values.into_values() {
                if let Value::Interface(ptr) = value {
                    self.graphics_ref(img, ptr, "Release")?;
                }
            }
        }
        Ok(())
    }

    pub(in crate::win) fn graphics_data(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [object, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let tag = if method == "SetName" {
            DEBUG_NAME_W
        } else if b == 0 {
            return Ok(INVALID_ARG);
        } else {
            guid(img, b)?
        };
        let value = match method {
            "GetPrivateData" => {
                if c == 0 {
                    return Ok(INVALID_ARG);
                }
                let capacity = d3d12::words::<1>(img, c)?[0] as usize;
                let objects = self.dxgi.private.objects();
                let Some(data) = objects.get(&object).and_then(|v| v.get(&tag)) else {
                    descriptor(img, c, 4)?;
                    return Ok(NOT_FOUND);
                };
                let tmp;
                let bytes = match data {
                    Value::Bytes(data) => data.as_ref(),
                    Value::Interface(ptr) => {
                        tmp = ptr.to_le_bytes();
                        &tmp
                    }
                };
                put(descriptor(img, c, 4)?, 0, bytes.len() as u32);
                if d == 0 {
                    return Ok(0);
                }
                if capacity < bytes.len() {
                    return Ok(MORE_DATA);
                }
                let p = img.writable(d, bytes.len())?;
                img.mem[p..p + bytes.len()].copy_from_slice(bytes);
                if let Value::Interface(ptr) = *data {
                    drop(objects);
                    self.graphics_ref(img, ptr, "AddRef")?;
                }
                return Ok(0);
            }
            "SetPrivateDataInterface" if c == 0 => Some(Value::Bytes(Box::new([0; 8]))),
            "SetPrivateDataInterface" => {
                if !self.graphics_ref(img, c, "AddRef")? {
                    return Ok(NO_INTERFACE);
                }
                Some(Value::Interface(c))
            }
            "SetName" if b != 0 => {
                // Preserve the original WCHARs, including the terminator and any lone surrogates.
                let p = img.offset(b, 2)?;
                let Some(len) = img.mem[p..img.mem.end(p).min(p + 32768 * 2)]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .position(|x| *x == [0, 0])
                else {
                    return Ok(INVALID_ARG);
                };
                let size = (len + 1) * 2;
                img.offset(b, size)?;
                Some(Value::Bytes(img.mem[p..p + size].into()))
            }
            "SetPrivateData" if d != 0 => {
                let size = c as u32 as usize;
                if size > 64 << 20 {
                    return Ok(0x8007000e);
                }
                let p = img.offset(d, size)?;
                Some(Value::Bytes(img.mem[p..p + size].into()))
            }
            _ => None,
        };
        let old = if let Some(value) = value {
            self.dxgi
                .private
                .objects()
                .entry(object)
                .or_default()
                .insert(tag, value)
        } else {
            let Some(old) = self
                .dxgi
                .private
                .objects()
                .get_mut(&object)
                .and_then(|v| v.remove(&tag))
            else {
                return Ok(1);
            };
            Some(old)
        };
        if let Some(Value::Interface(ptr)) = old {
            self.graphics_ref(img, ptr, "Release")?;
        }
        Ok(0)
    }
}

#[test]
fn name_includes_utf16_terminator_and_short_reads_only_change_size() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let p = img.stack - 256;
    let mut cpu = Cpu::default();
    cpu.gpr[1] = p;
    cpu.gpr[2] = p + 8;
    img.put64(p + 8, 0xde80_d83d_0041)?;
    assert_eq!(sys.graphics_data("SetName", &cpu, &mut img)?, 0);
    cpu.gpr[2] = p + 24;
    img.put64(p + 24, DEBUG_NAME_W as u64)?;
    img.put64(p + 32, (DEBUG_NAME_W >> 64) as u64)?;
    cpu.gpr[8] = p + 40;
    cpu.gpr[9] = p + 48;
    img.put64(p + 40, 6)?;
    img.put64(p + 48, u64::MAX)?;
    assert_eq!(
        sys.graphics_data("GetPrivateData", &cpu, &mut img)?,
        MORE_DATA
    );
    assert_eq!(img.read64(p + 40)?, 8);
    assert_eq!(img.read64(p + 48)?, u64::MAX);
    assert_eq!(sys.graphics_data("GetPrivateData", &cpu, &mut img)?, 0);
    assert_eq!(img.read64(p + 48)?, img.read64(p + 8)?);
    sys.clear_graphics_data(&mut img, p)?;
    assert_eq!(
        sys.graphics_data("GetPrivateData", &cpu, &mut img)?,
        NOT_FOUND
    );
    assert_eq!(img.read64(p + 40)?, 0);
    Ok(())
}

#[test]
fn a_private_interface_stays_with_the_dispatcher() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut cpu = Cpu::default();
    cpu.fast.attach(&img);
    let p = img.stack - 128;
    cpu.gpr[1] = 13;
    let data = Data::default();
    data.objects()
        .entry(13)
        .or_default()
        .insert(DEBUG_NAME_W, Value::Interface(7));
    assert_eq!(data.name(&cpu), None);
    cpu.gpr[2] = p;
    cpu.gpr[8] = p + 16;
    img.put64(p, DEBUG_NAME_W as u64).unwrap();
    img.put64(p + 8, (DEBUG_NAME_W >> 64) as u64).unwrap();
    img.put64(p + 16, 88).unwrap();
    assert_eq!(data.get(&cpu), None);
    assert_eq!(img.read64(p + 16).unwrap(), 88);
}
