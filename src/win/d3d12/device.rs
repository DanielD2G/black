use super::*;

const INVALID: u64 = dxgi::INVALID_ARG;
const UNSUPPORTED: u64 = 0x887a0004;
const NOT_IMPL: u64 = 0x80004001;

pub(super) fn reject(img: &mut Image, out: u64, status: u64) -> Result<u64> {
    if out != 0 {
        img.put64(out, 0)?;
    }
    Ok(status)
}

// Initial layouts on Device10 map to legacy resource states. This doesn't imply
// command-list support for enhanced barriers or arbitrary format casting.
fn initial_state(layout: u32) -> Option<u32> {
    Some(match layout {
        u32::MAX | 0 | 18 | 24 => 0,
        1 | 19 | 25 => GENERIC_READ,
        2 => RENDER_TARGET,
        3 | 20 | 26 => 8,
        4 => 0x10,
        5 => 0x20,
        6 | 21 => 0xc0,
        27 => 0x40,
        7 | 22 | 28 => COPY_SOURCE,
        8 | 23 | 29 => COPY_DEST,
        9 => RESOLVE_SOURCE,
        10 => RESOLVE_DEST,
        _ => return None,
    })
}

impl Graphics {
    pub(in crate::win) fn owns_object12(&self, ptr: u64) -> bool {
        ptr != 0
            && (self.roots.owns(ptr)
                || self.surfaces.contains_key(&ptr)
                || self.swap.index(ptr).is_some()
                || self.lists.contains_key(&ptr)
                || [
                    Device, Allocator, Queue, Resource, MemoryHeap, Target, Fence, QueryHeap,
                    Indirect,
                ]
                .into_iter()
                .any(|kind| self.is(kind, ptr)))
    }

    pub(super) fn target_info12(&self, method: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        match method {
            "Map" => reject(img, d, INVALID),
            "Unmap" => Ok(0),
            "GetHeapProperties" => {
                if b != 0 {
                    swap::write(img, b, &[1, 0, 0, 1, 1])?;
                }
                if c != 0 {
                    put32(img, c, 0)?;
                }
                Ok(0)
            }
            "GetDesc" => {
                let t = self.texture;
                swap::write(
                    img,
                    b,
                    &[
                        3,
                        0,
                        0,
                        0,
                        t.width,
                        0,
                        t.height,
                        0x10001,
                        self.swap.format(),
                        1,
                        0,
                        0,
                        u32::from(t.render_target),
                        0,
                    ],
                )?;
                Ok(b)
            }
            _ => Ok(INVALID),
        }
    }

    pub(super) fn resident_batch(&self, img: &dyn Guest, n: u32, ptr: u64) -> bool {
        // All live allocations are already backed. Evict is a hint on this backend.
        if n == 0 {
            return true;
        }
        let len = n as usize * 8;
        let Ok(bytes) = img.bytes(ptr, len) else {
            return false;
        };
        bytes.as_chunks::<8>().0.iter().all(|word| {
            let id = u64::from_le_bytes(*word);
            id != 0
                && (self.owns_residency(id)
                    || self.swap.index(id).is_some()
                    || self.roots.pipeline(id).is_ok())
        })
    }
}

impl System {
    fn resource10(&mut self, method: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
        let sp = cpu.gpr[4];
        let reserved = method == "CreateReservedResource2";
        let placed = method == "CreatePlacedResource2";
        let count = if reserved {
            48
        } else if placed {
            56
        } else {
            64
        };
        let out = img.read64(sp + count + 24)?;
        let layout = if reserved {
            cpu.gpr[8]
        } else {
            img.read64(sp + 40)?
        };
        let Some(state) = initial_state(layout as u32) else {
            return reject(img, out, INVALID);
        };
        if img.read64(sp + count)? as u32 != 0 || (!placed && img.read64(sp + count - 8)? != 0) {
            return reject(img, out, UNSUPPORTED);
        }
        let args = ResourceArgs {
            state,
            clear: if reserved {
                cpu.gpr[9]
            } else {
                img.read64(sp + 48)?
            },
            iid: img.read64(sp + count + 16)?,
            out,
        };
        if reserved {
            self.reserved12(img, cpu, words(img, cpu.gpr[2])?, args)
        } else if placed {
            self.placed12(img, cpu, args)
        } else {
            self.committed12(img, cpu, args)
        }
    }

    pub(super) fn device_method12(
        &mut self,
        method: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [b, c, d, sp] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9], cpu.gpr[4]];
        let g = &mut self.gpu12;
        match method {
            "GetCustomHeapProperties" => {
                swap::write(img, b, &g.capabilities.custom_heap(d as u32))?;
                Ok(b)
            }
            "MakeResident" | "Evict" => Ok(if g.resident_batch(img, b as u32, c) {
                0
            } else {
                INVALID
            }),
            "EnqueueMakeResident" => {
                if b as u32 > 1 || !g.resident_batch(img, c as u32, d) {
                    return Ok(INVALID);
                }
                let Some(fence) = g.fences.get_mut(&img.read64(sp + 40)?) else {
                    return Ok(INVALID);
                };
                fence.publish(img.read64(sp + 48)?, &mut self.sync);
                Ok(0)
            }
            "CreateCommandQueue1" => {
                let mut call = Cpu {
                    gpr: cpu.gpr,
                    ..Cpu::default()
                };
                call.gpr[8] = d;
                call.gpr[9] = img.read64(sp + 40)?;
                self.dispatch12("CreateCommandQueue", &call, img)
            }
            "CreateCommittedResource3" | "CreatePlacedResource2" | "CreateReservedResource2" => {
                self.resource10(method, cpu, img)
            }
            "RemoveDevice" => {
                self.lose12();
                Ok(0)
            }
            "GetRaytracingAccelerationStructurePrebuildInfo" => {
                if c != 0 {
                    swap::write(img, c, &[0; 6])?;
                }
                Ok(0)
            }
            "CheckDriverMatchingIdentifier" => Ok(if b as u32 == 0 { 2 } else { 1 }),
            "CreateSharedHandle" => reject(img, img.read64(sp + 48)?, UNSUPPORTED),
            "CreateMetaCommand" => reject(img, img.read64(sp + 56)?, UNSUPPORTED),
            "CreateHeap1" | "AddToStateObject" => reject(img, img.read64(sp + 40)?, UNSUPPORTED),
            "CreateStateObject" | "OpenSharedHandle" | "OpenExistingHeapFromAddress" => {
                reject(img, d, UNSUPPORTED)
            }
            "CreateProtectedResourceSession"
            | "CreateProtectedResourceSession1"
            | "CreateShaderCacheSession"
            | "OpenSharedHandleByName"
            | "OpenExistingHeapFromFileMapping"
            | "CreateLifetimeTracker" => reject(img, d, NOT_IMPL),
            "SetStablePowerState" | "SetBackgroundProcessingMode" | "ShaderCacheControl" => {
                Ok(NOT_IMPL)
            }
            "EnumerateMetaCommandParameters" => Ok(INVALID),
            "CreateSamplerFeedbackUnorderedAccessView" => Ok(UNSUPPORTED),
            _ if device_slot(method).is_some() => {
                let name = format!("d3d12.dll!{method}");
                Ok(imports::refuse(&name, "invalid arguments", cpu, img, sp).unwrap_or(INVALID))
            }
            _ => Err(format!("unknown D3D12 Device method {method}")),
        }
    }
}

#[test]
fn versioned_device_and_resource_interfaces_have_complete_tables() {
    for (kind, first, end) in [
        (Device, 3, 79),
        (Resource, 8, 17),
        (Target, 8, 17),
        (MemoryHeap, 8, 10),
        (Heap, 8, 11),
    ] {
        for slot in first..end {
            assert!(
                kind.methods()
                    .iter()
                    .chain(OBJECT_METHODS)
                    .any(|row| row.0 == slot),
                "{kind:?} slot {slot}"
            );
        }
    }
    assert!(Device.supports(0x3160c089aba72bb049f9aa66517f8718));
    assert!(!Device.supports(0x39ee5ae46623ddb4444ed4575405c344));
    assert!(!Device.supports(Resource.iid()));
    assert!(Target.supports(0x95a40464d7e95aa44aebea85be36ec3b));
    assert!(!MemoryHeap.supports(0x95a40464d7e95aa44aebea85be36ec3b));
}

#[test]
fn a_refused_device_method_clears_register_and_stack_outputs() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    let out = img.stack - 16;
    cpu.gpr[4] = img.stack - 128;
    cpu.gpr[9] = out;
    img.put64(cpu.gpr[4] + 40, out)?;
    for method in ["CreateCommandQueue", "CreateFence"] {
        img.put64(out, u64::MAX)?;
        assert_eq!(sys.device_method12(method, &cpu, &mut img)?, INVALID);
        assert_eq!(img.read64(out)?, 0, "{method}");
    }
    Ok(())
}

#[test]
fn refused_creations_clear_outputs_through_dispatch() -> Result<()> {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let mut sys = System::new(&img);
    let mut cpu = Cpu::default();
    sys.gpu12.objects[Device as usize] = Object {
        address: 0x40000,
        refs: 1,
    };
    cpu.gpr[1] = 0x40000;
    cpu.gpr[4] = img.stack - 128;
    let out = img.stack - 16;
    img.put64(cpu.gpr[4] + 40, out)?;
    for method in ["CreateCommandQueue", "CreateFence"] {
        cpu.gpr[8] = 8;
        cpu.gpr[9] = out;
        img.put64(out, u64::MAX)?;
        assert_eq!(sys.dispatch12(method, &cpu, &mut img)?, INVALID);
        assert_eq!(img.read64(out)?, 0, "{method}");
    }
    Ok(())
}
