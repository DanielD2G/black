use super::{API_1_0, INVALID, Vk, put, quad, word};
use std::{
    ffi::c_void,
    ptr::{null, null_mut},
    rc::Rc,
};

type Handle = *mut c_void;
type Ptr = *const c_void;

#[repr(C)]
#[derive(Default)]
struct Header {
    ty: u32,
    next: Ptr,
}

fn header(ty: u32) -> Header {
    Header { ty, next: null() }
}

#[repr(C)]
#[derive(Default)]
struct ApplicationInfo {
    header: Header,
    name: Ptr,
    version: u32,
    engine: Ptr,
    engine_version: u32,
    api_version: u32,
}

#[repr(C)]
#[derive(Default)]
struct InstanceInfo {
    header: Header,
    flags: u32,
    app: *const ApplicationInfo,
    layer_count: u32,
    layers: Ptr,
    extension_count: u32,
    extensions: Ptr,
}

#[repr(C)]
struct QueueInfo {
    header: Header,
    flags: u32,
    family: u32,
    count: u32,
    priorities: *const f32,
}

#[repr(C)]
#[derive(Default)]
struct DeviceInfo {
    header: Header,
    flags: u32,
    queue_count: u32,
    queues: *const QueueInfo,
    layer_count: u32,
    layers: Ptr,
    extension_count: u32,
    extensions: Ptr,
    features: Ptr,
}

#[repr(C)]
struct BufferInfo {
    header: Header,
    flags: u32,
    size: u64,
    usage: u32,
    sharing: u32,
    count: u32,
    families: Ptr,
}

#[repr(C)]
struct AllocationInfo {
    header: Header,
    size: u64,
    index: u32,
}

#[repr(C)]
#[derive(Default)]
struct Requirements {
    size: u64,
    alignment: u64,
    types: u32,
}

#[repr(C)]
struct PoolInfo {
    header: Header,
    flags: u32,
    family: u32,
}

#[repr(C)]
struct CommandInfo {
    header: Header,
    pool: Handle,
    level: u32,
    count: u32,
}

#[repr(C)]
struct BeginInfo {
    header: Header,
    flags: u32,
    inheritance: Ptr,
}

#[repr(C)]
#[derive(Default)]
struct SubmitInfo {
    header: Header,
    wait_count: u32,
    waits: Ptr,
    stages: Ptr,
    command_count: u32,
    commands: *const Handle,
    signal_count: u32,
    signals: Ptr,
}

#[repr(C)]
struct Barrier {
    header: Header,
    src: u32,
    dst: u32,
}

#[repr(C, align(8))]
struct Properties<const N: usize>([u8; N]);

#[cfg(target_os = "macos")]
#[repr(C)]
#[derive(Clone, Copy)]
struct ExtensionProperties {
    name: [u8; 256],
    version: u32,
}

unsafe extern "C" {
    fn vkCreateInstance(info: &InstanceInfo, alloc: Ptr, instance: &mut Handle) -> i32;
    fn vkDestroyInstance(instance: Handle, alloc: Ptr);
    fn vkEnumeratePhysicalDevices(instance: Handle, count: &mut u32, list: *mut Handle) -> i32;
    fn vkGetPhysicalDeviceProperties(physical: Handle, props: &mut Properties<824>);
    fn vkGetPhysicalDeviceMemoryProperties(physical: Handle, props: &mut Properties<520>);
    fn vkGetPhysicalDeviceQueueFamilyProperties(
        physical: Handle,
        count: &mut u32,
        families: *mut [u32; 6],
    );
    #[cfg(target_os = "macos")]
    fn vkEnumerateDeviceExtensionProperties(
        physical: Handle,
        layer: Ptr,
        count: &mut u32,
        properties: *mut ExtensionProperties,
    ) -> i32;
    fn vkCreateDevice(physical: Handle, info: &DeviceInfo, alloc: Ptr, device: &mut Handle) -> i32;
    fn vkGetDeviceQueue(device: Handle, family: u32, index: u32, queue: &mut Handle);
    fn vkDeviceWaitIdle(device: Handle) -> i32;
    fn vkQueueWaitIdle(queue: Handle) -> i32;
    fn vkDestroyDevice(device: Handle, alloc: Ptr);
    fn vkCreateBuffer(device: Handle, info: &BufferInfo, alloc: Ptr, buffer: &mut Handle) -> i32;
    fn vkGetBufferMemoryRequirements(device: Handle, buffer: Handle, req: &mut Requirements);
    fn vkBindBufferMemory(device: Handle, buffer: Handle, memory: Handle, offset: u64) -> i32;
    fn vkDestroyBuffer(device: Handle, buffer: Handle, alloc: Ptr);
    fn vkAllocateMemory(
        device: Handle,
        info: &AllocationInfo,
        alloc: Ptr,
        memory: &mut Handle,
    ) -> i32;
    fn vkMapMemory(
        device: Handle,
        memory: Handle,
        offset: u64,
        size: u64,
        flags: u32,
        data: &mut *mut u8,
    ) -> i32;
    fn vkUnmapMemory(device: Handle, memory: Handle);
    fn vkFreeMemory(device: Handle, memory: Handle, alloc: Ptr);
    fn vkCreateCommandPool(device: Handle, info: &PoolInfo, alloc: Ptr, pool: &mut Handle) -> i32;
    fn vkAllocateCommandBuffers(device: Handle, info: &CommandInfo, command: &mut Handle) -> i32;
    fn vkBeginCommandBuffer(command: Handle, info: &BeginInfo) -> i32;
    fn vkCmdCopyBuffer(command: Handle, src: Handle, dst: Handle, count: u32, regions: &[u64; 3]);
    fn vkCmdPipelineBarrier(
        command: Handle,
        src: u32,
        dst: u32,
        flags: u32,
        count: u32,
        barrier: &Barrier,
        buffers: u32,
        buffer_barriers: Ptr,
        images: u32,
        image_barriers: Ptr,
    );
    fn vkEndCommandBuffer(command: Handle) -> i32;
    fn vkQueueSubmit(queue: Handle, count: u32, submit: &SubmitInfo, fence: Handle) -> i32;
    fn vkDestroyCommandPool(device: Handle, pool: Handle, alloc: Ptr);
}

fn check(rc: i32) -> Vk {
    if rc == 0 { Ok(()) } else { Err(rc) }
}

pub(super) struct Instance(Handle);

impl Drop for Instance {
    fn drop(&mut self) {
        unsafe { vkDestroyInstance(self.0, null()) }
    }
}

impl Instance {
    pub fn open() -> Vk<Rc<Self>> {
        #[cfg(black_mac_vulkan)]
        super::super::dxgi::init_moltenvk();
        // Android can accept a null pApplicationInfo yet expose no adapters.
        // Request the Vulkan 1.0 contract advertised by the guest bridge.
        let app = ApplicationInfo {
            header: header(0),
            api_version: API_1_0,
            ..Default::default()
        };
        // The Mac backend links MoltenVK. Its mandatory portability subset
        // requires properties2 even for a guest restricted to Vulkan 1.0.
        #[cfg(target_os = "macos")]
        let extension = c"VK_KHR_get_physical_device_properties2".as_ptr();
        let info = InstanceInfo {
            header: header(1),
            app: &app,
            #[cfg(target_os = "macos")]
            extension_count: 1,
            #[cfg(target_os = "macos")]
            extensions: std::ptr::from_ref(&extension).cast(),
            ..Default::default()
        };
        let mut raw = null_mut();
        check(unsafe { vkCreateInstance(&info, null(), &mut raw) })?;
        Ok(Rc::new(Self(raw)))
    }

    pub fn adapters(self: &Rc<Self>) -> Vk<Vec<Adapter>> {
        let mut count = 0;
        check(unsafe { vkEnumeratePhysicalDevices(self.0, &mut count, null_mut()) })?;
        if count == 0 {
            return Ok(Vec::new());
        }
        if count > 64 {
            return Err(INVALID);
        }
        let mut devices = vec![null_mut(); count as usize];
        check(unsafe { vkEnumeratePhysicalDevices(self.0, &mut count, devices.as_mut_ptr()) })?;
        Ok(devices
            .into_iter()
            .take(count as usize)
            .filter_map(|raw| Adapter::query(self.clone(), raw))
            .collect())
    }
}

pub(super) const MAX_ALLOCATIONS: usize = 256;
pub(super) const MAP_ALIGNMENT: u64 = 64;
pub(super) const HEAP_LIMIT: u64 = 64 << 20;

pub(super) struct Adapter {
    instance: Rc<Instance>,
    raw: Handle,
    family: u32,
    memory_type: u32,
    pub properties: [u8; 824],
    pub memory: [u8; 520],
    pub heap_size: u64,
    pub granularity: [u32; 3],
}

impl Adapter {
    fn query(instance: Rc<Instance>, raw: Handle) -> Option<Self> {
        let mut families = [[0; 6]; 64];
        let mut count = families.len() as u32;
        let mut memory = Properties([0; 520]);
        let mut props = Properties([0; 824]);
        unsafe {
            vkGetPhysicalDeviceQueueFamilyProperties(raw, &mut count, families.as_mut_ptr());
            vkGetPhysicalDeviceMemoryProperties(raw, &mut memory);
            vkGetPhysicalDeviceProperties(raw, &mut props);
        }
        let family = families
            .iter()
            .take(count as usize)
            .position(|q| q[0] & 7 != 0 && q[1] != 0)?;
        let granularity = families[family][3..6].try_into().unwrap();
        let types = word(&memory.0, 0).min(32) as usize;
        let index = (0..types).find(|&i| word(&memory.0, 4 + i * 8) & 6 == 6)?;
        let heap = word(&memory.0, 8 + index * 8);
        if heap >= word(&memory.0, 260).min(16) {
            return None;
        }
        let heap_offset = 264 + heap as usize * 16;
        let heap_size = quad(&memory.0, heap_offset).min(HEAP_LIMIT);
        if heap_size == 0 {
            return None;
        }
        // Only the host-visible, coherent transfer heap is addressable by the guest.
        let mut exposed = [0; 520];
        put(&mut exposed, 0, 1);
        put(&mut exposed, 4, word(&memory.0, 4 + index * 8) & 15);
        put(&mut exposed, 260, 1);
        exposed[264..272].copy_from_slice(&heap_size.to_le_bytes());
        put(&mut exposed, 272, word(&memory.0, heap_offset + 8) & 1);
        let mut properties = [0; 824];
        put(&mut properties, 0, API_1_0);
        let name_len = props.0[20..276].iter().position(|&b| b == 0).unwrap_or(255);
        properties[4..20 + name_len].copy_from_slice(&props.0[4..20 + name_len]);
        put(&mut properties, 332, MAX_ALLOCATIONS as u32);
        properties[344..352].copy_from_slice(&props.0[344..352]);
        properties[600..608].copy_from_slice(&MAP_ALIGNMENT.to_le_bytes());
        properties[776..800].copy_from_slice(&props.0[776..800]);
        Some(Self {
            instance,
            raw,
            family: family as u32,
            memory_type: index as u32,
            properties,
            memory: exposed,
            heap_size,
            granularity,
        })
    }

    #[cfg(target_os = "macos")]
    fn portability_subset(&self) -> Vk<bool> {
        // VkExtensionProperties holds a 256-byte name and a version word.
        // Portability devices require this extension. Other ICDs can reject it.
        let mut count = 0;
        unsafe {
            check(vkEnumerateDeviceExtensionProperties(
                self.raw,
                null(),
                &mut count,
                null_mut(),
            ))?;
        }
        if count == 0 {
            return Ok(false);
        }
        let mut entries = vec![
            ExtensionProperties {
                name: [0; 256],
                version: 0
            };
            count as usize
        ];
        unsafe {
            check(vkEnumerateDeviceExtensionProperties(
                self.raw,
                null(),
                &mut count,
                entries.as_mut_ptr(),
            ))?;
        }
        Ok(entries.iter().take(count as usize).any(|entry| {
            entry
                .name
                .starts_with(c"VK_KHR_portability_subset".to_bytes_with_nul())
        }))
    }

    pub fn open(&self, priority: f32) -> Vk<Rc<Device>> {
        let queue = QueueInfo {
            header: header(2),
            flags: 0,
            family: self.family,
            count: 1,
            priorities: &priority,
        };
        #[cfg(target_os = "macos")]
        let extension = c"VK_KHR_portability_subset".as_ptr();
        let info = DeviceInfo {
            header: header(3),
            #[cfg(target_os = "macos")]
            extension_count: u32::from(self.portability_subset()?),
            #[cfg(target_os = "macos")]
            extensions: std::ptr::from_ref(&extension).cast(),
            queue_count: 1,
            queues: &queue,
            ..Default::default()
        };
        let mut raw = null_mut();
        check(unsafe { vkCreateDevice(self.raw, &info, null(), &mut raw) })?;
        let mut device = Device {
            _instance: self.instance.clone(),
            raw,
            memory_type: self.memory_type,
            queue: null_mut(),
            pool: null_mut(),
            command: null_mut(),
        };
        unsafe { vkGetDeviceQueue(raw, self.family, 0, &mut device.queue) };
        if device.queue.is_null() {
            return Err(INVALID);
        }
        let pool = PoolInfo {
            header: header(39),
            flags: 2,
            family: self.family,
        };
        let mut handle = null_mut();
        check(unsafe { vkCreateCommandPool(raw, &pool, null(), &mut handle) })?;
        device.pool = handle;
        let command = CommandInfo {
            header: header(40),
            pool: handle,
            level: 0,
            count: 1,
        };
        check(unsafe { vkAllocateCommandBuffers(raw, &command, &mut device.command) })?;
        Ok(Rc::new(device))
    }
}

pub(super) struct Device {
    _instance: Rc<Instance>,
    raw: Handle,
    queue: Handle,
    memory_type: u32,
    pool: Handle,
    command: Handle,
}

impl Drop for Device {
    fn drop(&mut self) {
        unsafe {
            if !self.pool.is_null() {
                vkDestroyCommandPool(self.raw, self.pool, null());
            }
            vkDestroyDevice(self.raw, null());
        }
    }
}

pub(super) struct Buffer {
    device: Rc<Device>,
    raw: Handle,
    pub size: u64,
    pub usage: u32,
    pub required: u64,
    pub alignment: u64,
}

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            vkDestroyBuffer(self.device.raw, self.raw, null());
        }
    }
}

pub(super) struct Memory {
    device: Rc<Device>,
    raw: Handle,
    data: *mut u8,
    size: u64,
}

impl Drop for Memory {
    fn drop(&mut self) {
        unsafe {
            vkUnmapMemory(self.device.raw, self.raw);
            vkFreeMemory(self.device.raw, self.raw, null());
        }
    }
}

impl Memory {
    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn bytes(&mut self) -> &mut [u8] {
        // Native submissions complete before the mapping can be accessed again.
        unsafe { std::slice::from_raw_parts_mut(self.data, self.size as usize) }
    }
}

impl Device {
    pub fn wait(&self, queue: bool) -> Vk {
        check(unsafe {
            if queue {
                vkQueueWaitIdle(self.queue)
            } else {
                vkDeviceWaitIdle(self.raw)
            }
        })
    }

    pub fn buffer(self: &Rc<Self>, size: u64, usage: u32) -> Vk<Buffer> {
        let info = BufferInfo {
            header: header(12),
            flags: 0,
            size,
            usage,
            sharing: 0,
            count: 0,
            families: null(),
        };
        let mut raw = null_mut();
        check(unsafe { vkCreateBuffer(self.raw, &info, null(), &mut raw) })?;
        let mut req = Requirements::default();
        unsafe { vkGetBufferMemoryRequirements(self.raw, raw, &mut req) };
        let buffer = Buffer {
            device: self.clone(),
            raw,
            size,
            usage,
            required: req.size,
            alignment: req.alignment,
        };
        if req.types & (1 << self.memory_type) == 0
            || req.size < size
            || !req.alignment.is_power_of_two()
        {
            return Err(INVALID);
        }
        Ok(buffer)
    }

    pub fn allocate(self: &Rc<Self>, size: u64) -> Vk<Memory> {
        let info = AllocationInfo {
            header: header(5),
            size,
            index: self.memory_type,
        };
        if size == 0 || size > HEAP_LIMIT {
            return Err(-2);
        }
        let mut raw = null_mut();
        check(unsafe { vkAllocateMemory(self.raw, &info, null(), &mut raw) })?;
        let mut data = null_mut();
        let rc = unsafe { vkMapMemory(self.raw, raw, 0, size, 0, &mut data) };
        if rc != 0 || data.is_null() {
            unsafe {
                vkFreeMemory(self.raw, raw, null());
            }
            return Err(if rc != 0 { rc } else { -5 });
        }
        unsafe {
            data.write_bytes(0, size as usize);
        }
        Ok(Memory {
            device: self.clone(),
            raw,
            data,
            size,
        })
    }

    pub fn bind(&self, buffer: &Buffer, memory: &Memory, offset: u64) -> Vk {
        check(unsafe { vkBindBufferMemory(self.raw, buffer.raw, memory.raw, offset) })
    }

    pub fn submit(&self, copies: &[(&Buffer, &Buffer, [u64; 3])]) -> Vk {
        let begin = BeginInfo {
            header: header(42),
            flags: 1,
            inheritance: null(),
        };
        let cmd = self.command;
        check(unsafe { vkBeginCommandBuffer(cmd, &begin) })?;
        for (i, (src, dst, region)) in copies.iter().enumerate() {
            let last = i + 1 == copies.len();
            let barrier = Barrier {
                header: header(46),
                src: 0x1000,
                dst: if last { 0x2000 } else { 0x1800 },
            };
            unsafe {
                vkCmdCopyBuffer(cmd, src.raw, dst.raw, 1, region);
                vkCmdPipelineBarrier(
                    cmd,
                    0x1000,
                    if last { 0x4000 } else { 0x1000 },
                    0,
                    1,
                    &barrier,
                    0,
                    null(),
                    0,
                    null(),
                );
            }
        }
        check(unsafe { vkEndCommandBuffer(cmd) })?;
        let submit = SubmitInfo {
            header: header(4),
            command_count: 1,
            commands: &cmd,
            ..Default::default()
        };
        check(unsafe { vkQueueSubmit(self.queue, 1, &submit, null_mut()) })?;
        self.wait(true)
    }
}
