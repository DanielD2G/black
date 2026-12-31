use super::*;

pub(in crate::win::d3d11) const RESOURCE: u128 = 0x2d866a02455e7bb44952d12bdc8e63f3;
const BUFFER: u128 = 0x37b0220735eb50a24fcdd1ee48570b85;
pub(in crate::win::d3d11) const TEXTURE: u128 = 0x9c4fd3359548b49a4e89d2086f15aaf2;
const VOLUME: u128 = 0x0e256ebeab9dafa84357f56d037e866e;
const UAV: u128 = 0x80630a0116f3118648f67f5c28acf509;
pub(in crate::win::d3d11) const VIEW: u128 = 0xd18ee0ebdba9f4b7412bbb2e839d1216;
const SRV: u128 = 0xb2104741d736cab14e1a8192b0e06fe0;
const SAMPLER: u128 = 0xa5e3b4f9d0f010984487564cda6fea51;

impl Object {
    pub(super) fn new(kind: Kind, id: u32, usage: u32) -> Self {
        Self {
            kind,
            id,
            usage,
            refs: 1,
            priority: 0x78000000,
            mapping: 0,
            mapped: false,
            version: 0,
        }
    }

    pub(super) fn retain(&mut self) -> Result<u64> {
        self.refs = self
            .refs
            .checked_add(1)
            .ok_or("D3D11 material reference overflow")?;
        Ok(u64::from(self.refs))
    }

    fn dimension(&self) -> u32 {
        let depth = match self.kind {
            Texture { depth, .. } => depth,
            Staging { layout, .. } => layout.depth,
            _ => return 1,
        };
        if depth == 0 { 3 } else { 4 }
    }

    fn supports(&self, iid: u128) -> bool {
        matches!(iid, dxgi::IUNKNOWN | DEVICE_CHILD)
            || matches!((self.dimension(), iid), (3, TEXTURE) | (4, VOLUME))
            || matches!(
                (self.kind, iid),
                (Texture { .. } | Staging { .. }, RESOURCE)
                    | (Uniform(_) | ShaderBuffer(_), BUFFER | RESOURCE)
                    | (
                        View {
                            unordered: false,
                            ..
                        },
                        VIEW | SRV
                    )
                    | (
                        View {
                            unordered: true,
                            ..
                        },
                        VIEW | UAV
                    )
                    | (Sampler(_), SAMPLER)
            )
    }
}

impl Material {
    pub(super) fn retain(&mut self, ptr: u64) -> Result<u64> {
        self.objects
            .get_mut(&ptr)
            .ok_or("D3D11 missing material")?
            .retain()
    }
}

pub(in crate::win::d3d11) fn describe(img: &mut Image, addr: u64, words: &[u32]) -> Result<()> {
    let size = std::mem::size_of_val(words);
    let start = img.writable(addr, size)?;
    for (dst, src) in img.mem[start..start + size]
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(words)
    {
        dst.copy_from_slice(&src.to_le_bytes());
    }
    Ok(())
}

impl Graphics {
    pub(super) fn release_material11(&mut self, ptr: u64) -> Result<u64> {
        let objects = &mut self.material.objects;
        let obj = objects.get_mut(&ptr).ok_or("D3D11 material release")?;
        obj.refs -= 1;
        if obj.refs != 0 {
            return Ok(u64::from(obj.refs));
        }
        let mut obj = objects.remove(&ptr).unwrap();
        let target = self.material.target_reads.remove(&ptr).is_some();
        let borrowed = if target {
            obj.id == u32::MAX
        } else {
            matches!(obj.kind, View { texture, .. }
                if objects.get(&texture).is_some_and(|o| o.id == obj.id))
        };
        let owned_id = if obj.id == buffer::ID {
            self.material.buffer_objects -= 1;
            if let ShaderBuffer([size, ..]) = obj.kind {
                self.material.buffer_bytes -= size;
            }
            self.material.structured.remove(&ptr).map(|(id, _)| id)
        } else if let Staging { layout, .. } = obj.kind {
            if self.release_stage11(ptr, layout)? {
                obj.mapping = 0;
            }
            None
        } else {
            (!borrowed).then_some(obj.id)
        };
        if let Some(id) = owned_id {
            #[cfg(feature = "lab")]
            let local = if let Some(client) = self.draw.remote.as_mut() {
                client.record(display::RELEASE, &[id], &[])?;
                false
            } else {
                true
            };
            #[cfg(not(feature = "lab"))]
            let local = true;
            if local {
                check(
                    unsafe { black_gpu_material_release(self.raw, id) },
                    "material release",
                )?;
            }
            self.material.free_ids.push(id);
        }
        if obj.mapped && obj.id != buffer::ID {
            self.material.mapped -= 1;
        }
        self.forget_metadata(ptr);
        if obj.mapping != 0 {
            self.trash.push(obj.mapping);
        }
        self.trash.push(ptr);
        if target {
            self.release_target11(false)?;
        } else if let View { texture, .. } = obj.kind {
            if self.geometry.contains(texture) {
                self.release_geometry11(texture)?;
            } else {
                self.release_material11(texture)?;
            }
        }
        Ok(0)
    }
}

impl System {
    pub(super) fn add_material11(&mut self, img: &mut Image, obj: Object, out: u64) -> Result<u64> {
        let table = match obj.kind {
            Texture { .. } | Uniform(_) | Staging { .. } | ShaderBuffer(_) => 0,
            View { .. } => 1,
            Sampler(_) => 2,
        };
        let ptr = self.resource_object11(img, table)?;
        img.put64(out, ptr)?;
        self.gpu.material.objects.insert(ptr, obj);
        Ok(0)
    }

    pub(in crate::win::d3d11) fn resource_object11(
        &mut self,
        img: &mut Image,
        table: usize,
    ) -> Result<u64> {
        self.gpu.used = true;
        if self.gpu.material.tables[table] == 0 {
            let methods = &[
                (3, "GetDevice"),
                (4, "GetPrivateData"),
                (5, "SetPrivateData"),
                (6, "SetPrivateDataInterface"),
                (7, ["GetType", "GetResource", "GetDesc"][table]),
                (
                    8,
                    if table == 0 {
                        "SetEvictionPriority"
                    } else {
                        "GetDesc"
                    },
                ),
                (9, "GetEvictionPriority"),
                (10, "GetDesc"),
            ];
            let len = [8, 6, 5][table];
            let ptr = self.interface11(img, &methods[..len])?;
            self.gpu.material.tables[table] = img.read64(ptr)?;
        }
        let ptr = self.alloc(img, 8)?;
        img.put64(ptr, self.gpu.material.tables[table])?;
        Ok(ptr)
    }

    pub(in crate::win::d3d11) fn material_object11(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [this, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        let m = &mut self.gpu.material;
        let o = m.objects.get_mut(&this).ok_or("D3D11 material")?;
        match method {
            "QueryInterface" => {
                if b == 0 || c == 0 {
                    return Ok(0x80004003);
                }
                let p = img.offset(b, 16)?;
                let iid = u128::from_le_bytes(img.mem[p..p + 16].try_into().unwrap());
                if !o.supports(iid) {
                    img.put64(c, 0)?;
                    return Ok(0x80004002);
                }
                img.put64(c, this)?;
                m.retain(this)?;
            }
            "AddRef" => return m.retain(this),
            "Release" => return self.gpu.release_material11(this),
            "GetType" => describe(img, b, &[o.dimension()])?,
            "SetEvictionPriority" => o.priority = b as u32,
            "GetEvictionPriority" => return Ok(o.priority.into()),
            "GetResource" => {
                let View { texture, .. } = o.kind else {
                    return Err("D3D11 expected view".into());
                };
                img.put64(b, texture)?;
                if texture == self.gpu.target {
                    self.gpu.target_refs.retain(false)?;
                } else if self.gpu.geometry.contains(texture) {
                    self.gpu.geometry.retain(texture)?;
                } else {
                    m.retain(texture)?;
                }
            }
            "GetDesc" => match o.kind {
                ShaderBuffer(desc) => describe(img, b, &desc)?,
                View {
                    dimension: 1,
                    unordered: true,
                    format,
                    base,
                    count,
                    first_layer,
                    ..
                } => describe(img, b, &[format, 1, base, count, first_layer])?,
                Staging { layout, access, .. } if layout.depth != 0 => describe(
                    img,
                    b,
                    &[
                        layout.width,
                        layout.height,
                        layout.depth,
                        layout.levels,
                        layout.format,
                        3,
                        0,
                        access,
                        0,
                    ],
                )?,
                Staging { layout, access, .. } => describe(
                    img,
                    b,
                    &[
                        layout.width,
                        layout.height,
                        layout.levels,
                        1,
                        layout.format,
                        1,
                        0,
                        3,
                        0,
                        access,
                        0,
                    ],
                )?,
                Texture {
                    width,
                    height,
                    depth,
                    levels,
                    format,
                    bind,
                    misc,
                    ..
                } if depth != 0 => describe(
                    img,
                    b,
                    &[width, height, depth, levels, format, o.usage, bind, 0, misc],
                )?,
                Texture {
                    width,
                    bind,
                    height,
                    samples,
                    levels,
                    format,
                    layers,
                    misc,
                    ..
                } => describe(
                    img,
                    b,
                    &[
                        width, height, levels, layers, format, samples, 0, o.usage, bind, 0, misc,
                    ],
                )?,
                View {
                    unordered: true,
                    dimension,
                    format,
                    base,
                    layer_count,
                    ..
                } => describe(
                    img,
                    b,
                    &[
                        format,
                        dimension,
                        base,
                        0,
                        if matches!(dimension, 5 | 8) {
                            layer_count
                        } else {
                            0
                        },
                    ],
                )?,
                View {
                    dimension,
                    format,
                    base,
                    count,
                    first_layer,
                    layer_count,
                    ..
                } => describe(
                    img,
                    b,
                    &[
                        format,
                        dimension,
                        base,
                        if dimension == 6 { 0 } else { count },
                        first_layer,
                        match dimension {
                            5 => layer_count,
                            10 => layer_count / 6,
                            _ => 0,
                        },
                    ],
                )?,
                Sampler(desc) => describe(img, b, &desc)?,
                Uniform(size) => describe(
                    img,
                    b,
                    &[
                        size,
                        o.usage,
                        4,
                        if o.usage == 2 { 0x10000 } else { 0 },
                        0,
                        0,
                    ],
                )?,
            },
            _ => unreachable!(),
        }
        Ok(0)
    }
}
