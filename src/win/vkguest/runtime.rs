use super::{backend, transfer::Device, *};
use std::{collections::BTreeMap, rc::Rc};

#[derive(Default)]
pub(super) struct Ids(u64);

impl Ids {
    pub fn issue(&mut self) -> Vk<u64> {
        self.0 = self.0.checked_add(1).ok_or(-10)?;
        0x564b_0000_0000u64.checked_add(self.0).ok_or(-10)
    }
}

pub(super) struct Instance {
    _host: Rc<backend::Instance>,
    adapters: BTreeMap<u64, backend::Adapter>,
}

#[derive(Default)]
pub(in crate::win) struct State {
    ids: Ids,
    pub(super) instances: BTreeMap<u64, Instance>,
    pub(super) devices: BTreeMap<u64, Device>,
}

impl State {
    pub(super) fn create_instance(&mut self, out: &mut [u8]) -> Vk {
        if self.instances.len() >= 16 {
            return Err(-10);
        }
        let host = backend::Instance::open()?;
        let mut adapters = BTreeMap::new();
        for adapter in host.adapters()? {
            adapters.insert(self.ids.issue()?, adapter);
        }
        let id = self.ids.issue()?;
        self.instances.insert(
            id,
            Instance {
                _host: host,
                adapters,
            },
        );
        out.copy_from_slice(&id.to_le_bytes());
        Ok(())
    }

    fn adapter(&self, id: u64) -> Vk<(u64, &backend::Adapter)> {
        self.instances
            .iter()
            .find_map(|(&owner, instance)| {
                instance.adapters.get(&id).map(|adapter| (owner, adapter))
            })
            .ok_or(INVALID)
    }

    fn create_device(&mut self, physical: u64, priority: f32, out: &mut [u8]) -> Vk {
        if self.devices.len() >= 8 {
            return Err(-10);
        }
        let (instance, adapter) = self.adapter(physical)?;
        let host = adapter.open(priority)?;
        let heap = adapter.heap_size;
        let id = self.ids.issue()?;
        let queue = self.ids.issue()?;
        self.devices
            .insert(id, Device::new(instance, queue, host, heap));
        out.copy_from_slice(&id.to_le_bytes());
        Ok(())
    }

    fn device(&mut self, op: &str, id: u64) -> Vk<(&mut Device, &mut Ids)> {
        let device = match op {
            "vkQueueWaitIdle" | "vkQueueSubmit" => {
                self.devices.values_mut().find(|d| d.queue == id)
            }
            "vkBeginCommandBuffer"
            | "vkEndCommandBuffer"
            | "vkResetCommandBuffer"
            | "vkCmdCopyBuffer" => self.devices.values_mut().find(|d| d.has_command(id)),
            _ => self.devices.get_mut(&id),
        }
        .ok_or(INVALID)?;
        Ok((device, &mut self.ids))
    }
}

impl System {
    fn vk_destroy_device(&mut self, id: u64) {
        if let Some(device) = self.vkguest.devices.remove(&id) {
            device.release_mappings(self);
        }
    }

    pub(super) fn vk_runtime(&mut self, op: &str, cpu: &Cpu, img: &mut Image) -> Vk {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let state = &mut self.vkguest;
        match op {
            "vkDestroyInstance" if b == 0 => {
                if state.instances.remove(&a).is_none() {
                    return Ok(());
                }
                let children: Vec<_> = state
                    .devices
                    .iter()
                    .filter(|(_, dev)| dev.instance == a)
                    .map(|(&id, _)| id)
                    .collect();
                for id in children {
                    self.vk_destroy_device(id);
                }
            }
            "vkEnumeratePhysicalDevices" => {
                let adapters = &state.instances.get(&a).ok_or(INVALID)?.adapters;
                let total = adapters.len();
                let count = output(img, b, 4)?;
                if c == 0 {
                    put(count, 0, total as u32);
                } else {
                    let n = total.min(word(count, 0) as usize);
                    if n != 0 {
                        let out = output(img, c, n * 8)?;
                        for (slot, id) in out.as_chunks_mut::<8>().0.iter_mut().zip(adapters.keys())
                        {
                            slot.copy_from_slice(&id.to_le_bytes());
                        }
                    }
                    put(output(img, b, 4)?, 0, n as u32);
                    if n < total {
                        return Err(5);
                    }
                }
            }
            "vkEnumerateDeviceLayerProperties" => {
                state.adapter(a)?;
                empty(img, 0, b)?;
            }
            "vkEnumerateDeviceExtensionProperties" => {
                state.adapter(a)?;
                empty(img, b, c)?;
            }
            "vkGetPhysicalDeviceProperties" => {
                let props = &state.adapter(a)?.1.properties;
                output(img, b, props.len())?.copy_from_slice(props);
            }
            "vkGetPhysicalDeviceFeatures" => {
                state.adapter(a)?;
                output(img, b, FEATURES_SIZE)?.fill(0);
            }
            "vkGetPhysicalDeviceMemoryProperties" => {
                let memory = &state.adapter(a)?.1.memory;
                output(img, b, memory.len())?.copy_from_slice(memory);
            }
            "vkGetPhysicalDeviceQueueFamilyProperties" => {
                let adapter = state.adapter(a)?.1;
                let count = output(img, b, 4)?;
                if c != 0 {
                    if word(count, 0) == 0 {
                        return Ok(());
                    }
                    let props = output(img, c, 24)?;
                    let [x, y, z] = adapter.granularity;
                    for (i, value) in [4, 1, 0, x, y, z].into_iter().enumerate() {
                        put(props, i * 4, value);
                    }
                }
                put(output(img, b, 4)?, 0, 1);
            }
            "vkCreateDevice" => {
                let priority = device_info(img, b, c)?;
                state.create_device(a, priority, output(img, d, 8)?)?;
            }
            "vkDestroyDevice" if b == 0 => self.vk_destroy_device(a),
            "vkGetDeviceQueue" => {
                let device = state.devices.get(&a).ok_or(INVALID)?;
                if b as u32 != 0 || c as u32 != 0 {
                    return Err(INVALID);
                }
                output(img, d, 8)?.copy_from_slice(&device.queue.to_le_bytes());
            }
            "vkDeviceWaitIdle" | "vkQueueWaitIdle" => {
                state.device(op, a)?.0.host.wait(op == "vkQueueWaitIdle")?
            }
            "vkMapMemory" => self.vk_map(cpu, img)?,
            "vkUnmapMemory" | "vkFreeMemory" => {
                let device = state.devices.get_mut(&a).ok_or(INVALID)?;
                if op == "vkFreeMemory" && c != 0 {
                    return Err(FEATURE);
                }
                if let Some(base) = device.unmap(img, b, op == "vkFreeMemory")? {
                    self.aligned_free(base).map_err(|_| INVALID)?;
                }
            }
            _ => {
                let (device, ids) = state.device(op, a)?;
                device.transfer(op, cpu, img, ids)?;
            }
        }
        Ok(())
    }
}
