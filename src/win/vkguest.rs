use super::{Cpu, Image, System};

#[cfg(any(target_os = "android", black_mac_vulkan))]
mod backend;
#[cfg(any(test, target_os = "android", black_mac_vulkan))]
mod commands;
mod loader;
#[cfg(any(target_os = "android", black_mac_vulkan))]
mod runtime;
#[cfg(test)]
mod tests;
#[cfg(any(target_os = "android", black_mac_vulkan))]
mod transfer;

#[cfg(any(target_os = "android", black_mac_vulkan))]
pub(super) use runtime::State;
#[cfg(not(any(target_os = "android", black_mac_vulkan)))]
#[derive(Default)]
pub(super) struct State;

type Vk<T = ()> = Result<T, i32>;
const API_1_0: u32 = 1 << 22;
const INVALID: i32 = -3;
const LAYER: i32 = -6;
const EXTENSION: i32 = -7;
const FEATURE: i32 = -8;
const INCOMPATIBLE: i32 = -9;
#[cfg(any(test, target_os = "android", black_mac_vulkan))]
const FEATURES_SIZE: usize = 220;

#[derive(PartialEq, Eq)]
enum Scope {
    Global,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    Instance,
    #[cfg(any(target_os = "android", black_mac_vulkan))]
    Device,
}

fn scope(name: &str) -> Option<Scope> {
    Some(match name {
        "vkGetInstanceProcAddr"
        | "vkCreateInstance"
        | "vkEnumerateInstanceVersion"
        | "vkEnumerateInstanceLayerProperties"
        | "vkEnumerateInstanceExtensionProperties" => Scope::Global,
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        "vkDestroyInstance"
        | "vkEnumeratePhysicalDevices"
        | "vkGetPhysicalDeviceProperties"
        | "vkGetPhysicalDeviceFeatures"
        | "vkGetPhysicalDeviceQueueFamilyProperties"
        | "vkGetPhysicalDeviceMemoryProperties"
        | "vkEnumerateDeviceLayerProperties"
        | "vkEnumerateDeviceExtensionProperties"
        | "vkCreateDevice" => Scope::Instance,
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        "vkGetDeviceProcAddr"
        | "vkFlushMappedMemoryRanges"
        | "vkInvalidateMappedMemoryRanges"
        | "vkDestroyDevice"
        | "vkGetDeviceQueue"
        | "vkQueueWaitIdle"
        | "vkDeviceWaitIdle"
        | "vkCreateBuffer"
        | "vkDestroyBuffer"
        | "vkGetBufferMemoryRequirements"
        | "vkAllocateMemory"
        | "vkBindBufferMemory"
        | "vkFreeMemory"
        | "vkMapMemory"
        | "vkUnmapMemory"
        | "vkCreateCommandPool"
        | "vkDestroyCommandPool"
        | "vkResetCommandPool"
        | "vkAllocateCommandBuffers"
        | "vkFreeCommandBuffers"
        | "vkBeginCommandBuffer"
        | "vkEndCommandBuffer"
        | "vkResetCommandBuffer"
        | "vkCmdCopyBuffer"
        | "vkQueueSubmit" => Scope::Device,
        _ => return None,
    })
}

pub(super) fn exports(op: &str) -> bool {
    scope(op).is_some() || loader::lookup(op).is_some()
}

fn read(img: &Image, addr: u64, len: usize) -> Vk<&[u8]> {
    if addr == 0 {
        return Err(INVALID);
    }
    let p = img.offset(addr, len).map_err(|_| INVALID)?;
    Ok(&img.mem[p..p + len])
}

fn output(img: &mut Image, addr: u64, len: usize) -> Vk<&mut [u8]> {
    if addr == 0 {
        return Err(INVALID);
    }
    let p = img.writable(addr, len).map_err(|_| INVALID)?;
    Ok(&mut img.mem[p..p + len])
}

fn word(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap())
}

fn quad(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().unwrap())
}

fn put(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn name(img: &Image, addr: u64) -> Vk<&str> {
    let p = img.offset(addr, 1).map_err(|_| INVALID)?;
    let n = img.mem[p..img.mem.end(p).min(p + 256)]
        .iter()
        .position(|&c| c == 0)
        .ok_or(INVALID)?;
    std::str::from_utf8(&read(img, addr, n + 1)?[..n]).map_err(|_| INVALID)
}

fn info(img: &Image, addr: u64, len: usize, ty: u32) -> Vk<&[u8]> {
    let data = read(img, addr, len)?;
    if word(data, 0) != ty {
        return Err(INVALID);
    }
    if quad(data, 8) != 0 {
        return Err(EXTENSION);
    }
    Ok(data)
}

fn creation(img: &Image, addr: u64, device: bool, allocator: u64) -> Vk<&[u8]> {
    let data = if device {
        info(img, addr, 72, 3)?
    } else {
        info(img, addr, 64, 1)?
    };
    if allocator != 0 || word(data, 16) != 0 {
        return Err(FEATURE);
    }
    if word(data, 32) != 0 {
        return Err(LAYER);
    }
    if word(data, 48) != 0 {
        return Err(EXTENSION);
    }
    Ok(data)
}

fn instance_info(img: &Image, addr: u64, allocator: u64) -> Vk {
    let data = creation(img, addr, false, allocator)?;
    let app = quad(data, 24);
    if app != 0 {
        let app = info(img, app, 48, 0)?;
        for p in [quad(app, 16), quad(app, 32)] {
            if p != 0 {
                name(img, p)?;
            }
        }
        let version = word(app, 44);
        if version != 0 && version & !0xfff != API_1_0 {
            return Err(INCOMPATIBLE);
        }
    }
    Ok(())
}

#[cfg(any(test, target_os = "android", black_mac_vulkan))]
fn device_info(img: &Image, addr: u64, allocator: u64) -> Vk<f32> {
    let data = creation(img, addr, true, allocator)?;
    let features = quad(data, 64);
    if features != 0 && read(img, features, FEATURES_SIZE)?.iter().any(|&v| v != 0) {
        return Err(FEATURE);
    }
    if word(data, 20) != 1 {
        return Err(INVALID);
    }
    let queue = info(img, quad(data, 24), 40, 2)?;
    if word(queue, 16) != 0 || word(queue, 20) != 0 || word(queue, 24) != 1 {
        return Err(INVALID);
    }
    let priority = f32::from_bits(word(read(img, quad(queue, 32), 4)?, 0));
    if !(0.0..=1.0).contains(&priority) {
        return Err(INVALID);
    }
    Ok(priority)
}

fn empty(img: &mut Image, layer: u64, count: u64) -> Vk {
    if layer != 0 {
        return Err(LAYER);
    }
    put(output(img, count, 4)?, 0, 0);
    Ok(())
}

impl System {
    fn vk_proc(&mut self, img: &Image, object: u64, symbol: u64, device: bool) -> Option<u64> {
        let symbol = name(img, symbol).ok()?;
        let kind = scope(symbol)?;
        #[cfg(any(target_os = "android", black_mac_vulkan))]
        let allowed = if device {
            kind == Scope::Device && self.vkguest.devices.contains_key(&object)
        } else if object == 0 {
            kind == Scope::Global
        } else {
            self.vkguest.instances.contains_key(&object)
        };
        #[cfg(not(any(target_os = "android", black_mac_vulkan)))]
        let allowed = !device && object == 0 && kind == Scope::Global;
        if !allowed {
            return None;
        }
        self.resolve(img, *self.modules.get("vulkan-1.dll")?, symbol.to_owned())
            .ok()
    }

    pub(super) fn vkguest_call(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> u64 {
        let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
        if matches!(op, "vkGetInstanceProcAddr" | "vkGetDeviceProcAddr") {
            return self
                .vk_proc(img, a, b, op == "vkGetDeviceProcAddr")
                .unwrap_or(0);
        }
        let result = match op {
            "vkEnumerateInstanceVersion" => output(img, a, 4).map(|out| put(out, 0, API_1_0)),
            "vkEnumerateInstanceLayerProperties" => empty(img, 0, a),
            "vkEnumerateInstanceExtensionProperties" => empty(img, a, b),
            "vkCreateInstance" => instance_info(img, a, b).and_then(|()| {
                let out = output(img, c, 8)?;
                self.vkguest.create_instance(out)
            }),
            #[cfg(any(target_os = "android", black_mac_vulkan))]
            _ => self.vk_runtime(op, cpu, img),
            #[cfg(not(any(target_os = "android", black_mac_vulkan)))]
            _ => Err(INCOMPATIBLE),
        };
        // Keep the extra loader dispatch out of successful transfers.
        let result = result.or_else(|error| match loader::lookup(op) {
            Some(entry) => entry.call(self, cpu, img),
            None => Err(error),
        });
        result.err().unwrap_or(0) as u32 as u64
    }
}

#[cfg(not(any(target_os = "android", black_mac_vulkan)))]
impl State {
    fn create_instance(&mut self, _: &mut [u8]) -> Vk {
        Err(INCOMPATIBLE)
    }
}
