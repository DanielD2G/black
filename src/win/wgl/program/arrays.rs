use super::*;

unsafe extern "C" {
    fn glEnableVertexAttribArray(index: u32);
    fn glDisableVertexAttribArray(index: u32);
    fn glVertexAttribPointer(
        index: u32,
        n: i32,
        ty: u32,
        normalized: u8,
        stride: i32,
        p: *const c_void,
    );
    fn glDrawArrays(mode: u32, first: i32, count: i32);
    fn glDrawElements(mode: u32, count: i32, ty: u32, p: *const c_void);
    fn glGetIntegerv(key: u32, out: *mut i32);
}
pub(super) fn extension(op: &str) -> bool {
    matches!(
        op,
        "glEnableVertexAttribArray" | "glDisableVertexAttribArray" | "glVertexAttribPointer"
    )
}

#[derive(Default, Clone, Copy)]
struct Attribute {
    enabled: bool,
    ptr: u64,
    components: i32,
    ty: u32,
    normalized: u8,
    stride: usize,
    width: usize,
}

impl Attribute {
    fn span(self, last: usize) -> Gl<usize> {
        last.checked_mul(self.stride)
            .and_then(|v| v.checked_add(self.width))
            .filter(|&len| len <= MAX_READ && self.width != 0)
            .ok_or(INVALID_OPERATION)
    }
}

#[derive(Default)]
pub(super) struct Arrays {
    inputs: [Attribute; 32],
    limit: usize,
    indices: Vec<u8>,
}

impl Arrays {
    fn attribute(&mut self, index: u32) -> Gl<&mut Attribute> {
        if self.limit == 0 {
            let mut n = 0;
            unsafe { glGetIntegerv(0x8869, &mut n) };
            self.limit = (n.max(0) as usize).min(self.inputs.len());
        }
        self.inputs[..self.limit]
            .get_mut(index as usize)
            .ok_or(INVALID_VALUE)
    }

    pub(super) fn call(&mut self, op: &str, cpu: &Cpu, img: &Image) -> Gl {
        let (a, b, c, d) = (
            cpu.gpr[1] as u32,
            cpu.gpr[2] as i32,
            cpu.gpr[8] as u32,
            cpu.gpr[9],
        );
        match op {
            "glEnableVertexAttribArray" | "glDisableVertexAttribArray" => {
                self.attribute(a)?.enabled = op == "glEnableVertexAttribArray";
                return Ok(());
            }
            "glVertexAttribPointer" => {
                let bytes = match c {
                    0x1400 | 0x1401 => 1,
                    0x1402 | 0x1403 => 2,
                    0x1406 => 4,
                    _ => return Err(INVALID_ENUM),
                };
                let stride = stack(cpu, img, 5)? as i32;
                if !(1..=4).contains(&b) || stride < 0 {
                    return Err(INVALID_VALUE);
                }
                let width = b as usize * bytes;
                let input = self.attribute(a)?;
                *input = Attribute {
                    enabled: input.enabled,
                    ptr: stack(cpu, img, 6)?,
                    components: b,
                    ty: c,
                    normalized: d as u8,
                    stride: if stride == 0 { width } else { stride as usize },
                    width,
                };
                return Ok(());
            }
            "glDrawArrays" | "glDrawElements" => (),
            _ => return Err(INVALID_OPERATION),
        }
        if a > 6 {
            return Err(INVALID_ENUM);
        }
        if b < 0 {
            return Err(INVALID_VALUE);
        }
        let elements = op == "glDrawElements";
        let last = if elements {
            let bytes = match c {
                0x1401 => 1,
                0x1403 => 2,
                0x1405 => 4,
                _ => return Err(INVALID_ENUM),
            };
            if b == 0 {
                return Ok(());
            }
            let len = b as usize * bytes;
            if len > MAX_READ {
                return Err(OUT_OF_MEMORY);
            }
            let start = img.offset(d, len).map_err(|_| INVALID_OPERATION)?;
            // A second guest thread must not increase an index between
            // validating the arrays and the driver consuming the elements.
            self.indices.clear();
            self.indices.extend_from_slice(&img.mem[start..start + len]);
            self.indices
                .chunks_exact(bytes)
                .map(|v| {
                    let mut value = [0; 4];
                    value[..bytes].copy_from_slice(v);
                    u32::from_le_bytes(value) as usize
                })
                .max()
                .unwrap()
        } else {
            if c == 0 {
                return Ok(());
            }
            if c > i32::MAX as u32 || b as usize + c as usize > i32::MAX as usize {
                return Err(INVALID_VALUE);
            }
            b as usize + c as usize - 1
        };
        if last >= MAX_READ {
            return Err(INVALID_VALUE);
        }
        let mut pointers = [null(); 32];
        for (slot, input) in pointers.iter_mut().zip(&self.inputs) {
            if !input.enabled {
                continue;
            }
            let len = input.span(last)?;
            let start = img.offset(input.ptr, len).map_err(|_| INVALID_OPERATION)?;
            *slot = img.mem[start..start + len].as_ptr().cast::<c_void>();
        }
        // No guest buffer objects are bound. Validate every enabled array
        // before publishing any host pointer, then withdraw all of them.
        unsafe {
            for (i, input) in self.inputs.iter().enumerate().filter(|(_, v)| v.enabled) {
                glVertexAttribPointer(
                    i as u32,
                    input.components,
                    input.ty,
                    input.normalized,
                    input.stride as i32,
                    pointers[i],
                );
                glEnableVertexAttribArray(i as u32);
            }
            if elements {
                glDrawElements(a, b, c, self.indices.as_ptr().cast());
            } else {
                glDrawArrays(a, b, c as i32);
            }
            for (i, input) in self.inputs.iter().enumerate() {
                if input.enabled {
                    glDisableVertexAttribArray(i as u32);
                    glVertexAttribPointer(i as u32, 4, 0x1406, 0, 0, null());
                }
            }
        }
        Ok(())
    }
}
