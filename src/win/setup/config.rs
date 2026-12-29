use super::*;
use std::collections::VecDeque;

const ROOT: u32 = 0x10;
const INVALID_POINTER: u64 = 3;
const INVALID_NODE: u64 = 5;
const NO_NODE: u64 = 13;
const FAILURE: u64 = 0x13;
const INVALID_DATA: u64 = 0x1f;
const NO_VALUE: u64 = 0x25;

/// The Win32 error of a CONFIGRET.
fn win32_error(code: u32, default: u32) -> u32 {
    match code {
        0 => 0,
        2 => 8,
        3 => 1784,
        4 => 1004,
        5 | 0x1e | 0x2f | 0x35 | 0x38 => 13,
        0x0d | 0x25 | 0x37 => 1168,
        0x10 => 183,
        0x1a => 122,
        0x1c => 6,
        0x1d => 1015,
        0x2e => 2,
        0x30..=0x32 => 1062,
        0x33 => 5,
        0x34 => 120,
        _ => default,
    }
}

struct Subscription {
    callback: u64,
    context: u64,
    hid: bool,
}

#[derive(Default)]
pub(super) struct Notifications {
    next: u64,
    subscriptions: BTreeMap<u64, Subscription>,
    events: VecDeque<(u64, bool, String)>,
    paths: BTreeMap<String, u64>,
}

impl Notifications {
    fn register(
        &mut self,
        img: &mut Image,
        filter: u64,
        context: u64,
        callback: u64,
        out: u64,
    ) -> Result<u64> {
        if img.writable(out, 8).is_err() {
            return Ok(0x13);
        }
        let Ok(at) = img.offset(filter, 416) else {
            return Ok(INVALID_DATA);
        };
        let data = &img.mem[at..at + 416];
        let word = |i| u32::from_le_bytes(data[i..i + 4].try_into().unwrap());
        if word(0) != 416 || img.callable(callback).is_err() || word(12) != 0 {
            return Ok(INVALID_DATA);
        }
        match word(8) {
            0 => (),
            1 | 2 => return Ok(0x34),
            _ => return Ok(INVALID_DATA),
        }
        let all = word(4) == 1;
        if word(4) > 1 || all && data[16..32] != [0; 16] {
            return Ok(INVALID_DATA);
        }
        if self.subscriptions.len() >= 256 {
            return Ok(2);
        }
        self.next += 1;
        let handle = 0x4e43_0000_0000 + self.next;
        self.subscriptions.insert(
            handle,
            Subscription {
                callback,
                context,
                hid: all || data[16..32] == xinput::hid::GUID,
            },
        );
        img.put64(out, handle)?;
        Ok(0)
    }
}

impl System {
    fn node_id(&self, node: u32) -> Option<String> {
        match node {
            ROOT => Some(ROOT_ID.into()),
            1..=4 if self.hid_mask() & (1 << (node - 1)) != 0 => {
                Some(pad_id(self.pad_identity(node as usize - 1)))
            }
            DISPLAY_BASE.. => self
                .device_sets
                .adapters
                .get((node - DISPLAY_BASE) as usize)
                .map(|dev| dev.instance.clone()),
            _ => None,
        }
    }

    pub(in crate::win) fn config_api(
        &mut self,
        op: &str,
        cpu: &Cpu,
        img: &mut Image,
    ) -> Result<u64> {
        let [a, b, c, d] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let wide = op.ends_with('W');
        match op {
            "CM_Register_Notification" => {
                return self.device_sets.notifications.register(img, a, b, c, d);
            }
            "CM_Unregister_Notification" => {
                let n = &mut self.device_sets.notifications;
                if n.subscriptions.remove(&a).is_none() {
                    return Ok(INVALID_DATA);
                }
                n.events.retain(|e| e.0 != a);
            }
            "CM_Locate_DevNodeA" | "CM_Locate_DevNodeW" => {
                if a == 0 || put(img, a, 0).is_err() {
                    return Ok(INVALID_POINTER);
                }
                let id = if b == 0 {
                    String::new()
                } else {
                    let Ok(id) = string(img, b, wide) else {
                        return Ok(INVALID_POINTER);
                    };
                    id
                };
                let node = if id.is_empty() || id.eq_ignore_ascii_case(ROOT_ID) {
                    ROOT
                } else {
                    let mut parts = id.split('\\');
                    if !(0..3).all(|_| parts.next().is_some_and(|p| !p.is_empty()))
                        || parts.next().is_some()
                    {
                        return Ok(0x1e);
                    }
                    let Some(node) = (1..=4)
                        .chain(DISPLAY_BASE..DISPLAY_BASE + self.device_sets.adapters.len() as u32)
                        .find(|&node| {
                            self.node_id(node)
                                .is_some_and(|v| v.eq_ignore_ascii_case(&id))
                        })
                    else {
                        return Ok(NO_NODE);
                    };
                    node
                };
                put(img, a, node)?;
            }
            "CM_Get_Parent" | "CM_Get_Device_ID_Size" => {
                if a == 0 || img.writable(a, 4).is_err() {
                    return Ok(INVALID_POINTER);
                }
                let parent = op == "CM_Get_Parent";
                if parent {
                    put(img, a, 0)?;
                }
                let Some(id) = self.node_id(b as u32) else {
                    return Ok(INVALID_NODE);
                };
                if parent && b as u32 == ROOT {
                    return Ok(NO_NODE);
                }
                put(img, a, if parent { ROOT } else { id.len() as u32 })?;
            }
            "CM_Get_Device_IDA" | "CM_Get_Device_IDW" => {
                if b == 0 {
                    return Ok(INVALID_POINTER);
                }
                let Some(id) = self.node_id(a as u32) else {
                    return Ok(INVALID_NODE);
                };
                let len = c as u32 as usize;
                if len < id.len() + usize::from(!wide) {
                    return Ok(0x1a);
                }
                let id = id.to_ascii_uppercase();
                if len == id.len() {
                    let Ok(at) = img.writable(b, len * 2) else {
                        return Ok(INVALID_POINTER);
                    };
                    for (pair, ch) in img.mem[at..at + len * 2]
                        .as_chunks_mut::<2>()
                        .0
                        .iter_mut()
                        .zip(id.bytes())
                    {
                        *pair = [ch, 0];
                    }
                } else if paths::write(img, b, &id, wide, id.len()).is_err() {
                    return Ok(INVALID_POINTER);
                }
            }
            "CM_MapCrToWin32Err" => return Ok(win32_error(a as u32, b as u32).into()),
            // A caller that reads the adapters through here expects the properties of a driver,
            // which this machine lacks. It must fail at the first step: an empty list would not.
            "CM_Get_Device_ID_ListA"
            | "CM_Get_Device_ID_ListW"
            | "CM_Get_Device_ID_List_SizeA"
            | "CM_Get_Device_ID_List_SizeW" => return Ok(FAILURE),
            "CM_Get_DevNode_PropertyW" => {
                return Ok(if self.node_id(a as u32).is_some() {
                    NO_VALUE
                } else {
                    INVALID_NODE
                });
            }
            _ => return Err(format!("unsupported configuration API {op}")),
        }
        Ok(0)
    }

    pub(in crate::win) fn notify_interface(&mut self, index: usize, connected: bool) {
        self.gaming_changed(index, connected);
        let n = &self.device_sets.notifications;
        if n.subscriptions.is_empty() {
            return;
        }
        let path = self.hid_name(index);
        let n = &mut self.device_sets.notifications;
        for (&h, sub) in &n.subscriptions {
            if sub.hid && n.events.len() < 1024 {
                n.events.push_back((h, connected, path.clone()));
            }
        }
    }

    pub(in crate::win) fn interface_pending(&self) -> bool {
        !self.device_sets.notifications.events.is_empty()
    }

    pub(in crate::win) fn next_interface(&mut self, img: &mut Image) -> Result<Option<[u64; 6]>> {
        let n = &mut self.device_sets.notifications;
        while let Some((h, connected, path)) = n.events.pop_front() {
            let Some(sub) = n.subscriptions.get(&h) else {
                continue;
            };
            if img.callable(sub.callback).is_err() {
                continue;
            }
            let (proc, context) = (sub.callback, sub.context);
            let bytes = 24 + (path.encode_utf16().count() as u64 + 1) * 2;
            let ptr = if let Some(&p) = n.paths.get(&path) {
                p
            } else {
                let p = self.alloc(img, bytes)?;
                img.put64(p, 0)?;
                let at = img.writable(p + 8, 16)?;
                img.mem[at..at + 16].copy_from_slice(&xinput::hid::GUID);
                paths::write(img, p + 24, &path, true, path.len())?;
                self.device_sets.notifications.paths.insert(path, p);
                p
            };
            return Ok(Some([proc, h, context, u64::from(!connected), ptr, bytes]));
        }
        Ok(None)
    }
}

#[test]
fn connected_hid_interface_shares_instance_and_disconnect_with_config_manager() {
    use crate::win::{
        mf::tests::Guest,
        xinput::{BlackPad, hid},
    };
    let mut g = Guest::new();
    let p = g.p;
    let (filter, notify, path, iface, dev, key, ty, buf, len) = (
        p,
        p + 416,
        p + 424,
        p + 1024,
        p + 1056,
        p + 1088,
        p + 1112,
        p + 1120,
        p + 1640,
    );
    g.bytes(filter, &[0; 416]);
    g.bytes(filter, &416u32.to_le_bytes());
    g.bytes(filter + 16, &hid::GUID);
    let cb = g.img.entry;
    assert_eq!(
        g.call(
            "cfgmgr32.dll!CM_Register_Notification",
            &[filter, 17, cb, notify]
        ),
        0
    );
    let h = g.qword(notify);
    let set = g.call(
        "setupapi.dll!SetupDiGetClassDevsW",
        &[filter + 16, 0, 0, 18],
    );
    assert!(g.sys.update_pad(2, Some(BlackPad::default())));
    let name = g.sys.hid_name(2);
    let event = g.sys.next_wave(&mut g.img).unwrap().unwrap();
    assert_eq!(&event[..4], &[cb, h, 17, 0]);
    assert_eq!(event[5], 24 + 2 * (name.len() as u64 + 1));
    assert_eq!(string(&g.img, event[4] + 24, true).unwrap(), name);
    g.text(path, &name.to_ascii_lowercase());
    g.bytes(iface, &32u32.to_le_bytes());
    g.bytes(dev, &32u32.to_le_bytes());
    assert_eq!(
        g.call(
            "setupapi.dll!SetupDiOpenDeviceInterfaceW",
            &[set, path, 0, iface]
        ),
        1
    );
    g.bytes(key, &mf::guid(0x026e516e_b814_414b_83cd_856d6fef4822));
    g.bytes(key + 16, &4u32.to_le_bytes());
    let prop = "setupapi.dll!SetupDiGetDeviceInterfacePropertyW";
    assert_eq!(g.call(prop, &[set, iface, key, ty, buf, 15, len, 0]), 0);
    assert_eq!((g.dword(ty), g.dword(len)), (13, 16));
    assert_eq!(g.call(prop, &[set, iface, key, ty, buf, 16, len, 0]), 1);
    assert_eq!(mf::guid_at(&g.img, buf).unwrap(), hid::GUID);
    assert_eq!(
        g.call("setupapi.dll!SetupDiEnumDeviceInfo", &[set, 0, dev]),
        1
    );
    g.bytes(key, &mf::guid(0x78c34fc8_104a_4aca_9ea4_524d52996e57));
    g.bytes(key + 16, &256u32.to_le_bytes());
    assert_eq!(
        g.call(
            "setupapi.dll!SetupDiGetDevicePropertyW",
            &[set, dev, key, ty, buf, 512, len, 0]
        ),
        1
    );
    let node = g.dword(dev + 20);
    assert_eq!(g.call("cfgmgr32.dll!CM_Locate_DevNodeW", &[ty, buf, 0]), 0);
    assert_eq!(g.dword(ty), node);
    assert_eq!(
        g.call(
            "cfgmgr32.dll!CM_Get_Device_IDA",
            &[u64::from(node), buf, 256, 0]
        ),
        0
    );
    assert!(string(&g.img, buf, false).unwrap().starts_with("HID\\VID_"));
    assert!(g.sys.update_pad(2, None));
    assert_eq!(g.call(prop, &[set, iface, key, ty, buf, 512, len, 0]), 0);
    assert_eq!(
        g.call(
            "cfgmgr32.dll!CM_Get_Device_IDA",
            &[u64::from(node), buf, 256, 0]
        ),
        INVALID_NODE
    );
    assert_eq!(g.call("cfgmgr32.dll!CM_Unregister_Notification", &[h]), 0);
    assert!(g.sys.next_wave(&mut g.img).unwrap().is_none());
}
