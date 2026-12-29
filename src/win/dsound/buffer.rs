use super::*;

pub(super) struct Device {
    initialized: bool,
    pub level: u32,
    pub primary: u64,
    pub gain: [f32; 2],
    pub listener: Spatial,
}

impl Device {
    pub fn new(initialized: bool) -> Self {
        Self {
            initialized,
            level: 1,
            primary: 0,
            gain: [1.; 2],
            listener: Spatial::listener(),
        }
    }
}

pub(super) struct Buffer {
    pub owner: u64,
    pub flags: u32,
    pub data: u64,
    pub shared: bool,
    pub len: u32,
    pub format: Format,
    pub frequency: u32,
    pub volume: i32,
    pub pan: i32,
    pub gain: [f32; 2],
    pub spatial: Option<Box<Spatial>>,
    pub playing: bool,
    pub looping: bool,
    pub lost: bool,
    pub phase: u64,
    pub next: u64,
    pub delay: usize,
    pub pending: VecDeque<mixer::Block>,
    pub notifications: Vec<(u32, u64)>,
    pub effects: Vec<effects::Filter>,
    locked: usize,
}

impl Buffer {
    fn new(owner: u64, flags: u32, format: Format, len: u32) -> Self {
        Self {
            owner,
            flags,
            data: 0,
            shared: false,
            len,
            format,
            frequency: format.rate,
            volume: 0,
            pan: 0,
            gain: [1.; 2],
            spatial: (flags & (PRIMARY | CTRL_3D) == CTRL_3D).then(|| Box::new(Spatial::source())),
            playing: false,
            looping: false,
            lost: false,
            phase: 0,
            next: 0,
            delay: 0,
            pending: VecDeque::new(),
            notifications: Vec::new(),
            effects: Vec::new(),
            locked: 0,
        }
    }

    fn duplicate(&mut self) -> Self {
        self.shared = true;
        Self {
            data: self.data,
            shared: true,
            frequency: self.frequency,
            volume: self.volume,
            pan: self.pan,
            gain: self.gain,
            spatial: self.spatial.clone(),
            ..Self::new(self.owner, self.flags, self.format, self.len)
        }
    }

    pub fn primary(&self) -> bool {
        self.flags & PRIMARY != 0
    }

    fn control(&self, flag: u32) -> DsResult<()> {
        if self.flags & flag == 0 {
            return Err(NO_CONTROL);
        }
        Ok(())
    }

    fn positions(&self, rate: u32) -> (u32, u32) {
        let offset = |phase: u64| (phase / u64::from(rate)) as u32 * self.format.stride;
        let play = offset(self.phase);
        // Queued samples are immutable. Keep the write lead beyond the last mixed frame.
        let write = if self.playing {
            (offset(self.next) + self.frequency / 100 * self.format.stride) % self.len
        } else {
            play
        };
        (play, write)
    }

    fn lock(&mut self, img: &mut Image, cpu: &Cpu, rate: u32) -> DsResult {
        let [mut offset, mut len] = [cpu.gpr[2] as u32, cpu.gpr[8] as u32];
        let p1 = cpu.gpr[9];
        let n1 = stack(cpu, img, 0)?;
        let p2 = stack(cpu, img, 1)?;
        let n2 = stack(cpu, img, 2)?;
        let flags = stack(cpu, img, 3)? as u32;
        put64(img, p1, 0)?;
        put32(img, n1, 0)?;
        if p2 != 0 {
            put64(img, p2, 0)?
        }
        if n2 != 0 {
            put32(img, n2, 0)?
        }
        if self.lost {
            return Err(LOST);
        }
        if flags & 1 != 0 {
            offset = self.positions(rate).1
        }
        if flags & 2 != 0 {
            len = self.len
        }
        if offset >= self.len || len > self.len || flags & !3 != 0 {
            return Err(INVALID);
        }
        let first = len.min(self.len - offset);
        let rest = len - first;
        img.writable(self.data, self.len as usize)
            .map_err(|_| LOST)?;
        put64(img, p1, self.data + u64::from(offset))?;
        put32(img, n1, first)?;
        if p2 != 0 && rest != 0 {
            put64(img, p2, self.data)?
        }
        if n2 != 0 {
            put32(img, n2, rest)?
        }
        self.locked = self.locked.saturating_add(len as usize);
        Ok(0)
    }

    fn unlock(&mut self, img: &Image, cpu: &Cpu) -> DsResult {
        let parts = [
            (cpu.gpr[2], cpu.gpr[8] as u32),
            (cpu.gpr[9], stack(cpu, img, 0)? as u32),
        ];
        let mut bytes = 0;
        for (p, n) in parts {
            if p == 0 {
                continue;
            }
            let at = p.checked_sub(self.data).ok_or(INVALID)?;
            if at >= self.len as u64 || at + n as u64 > self.len as u64 {
                return Err(INVALID);
            }
            bytes += n as usize;
        }
        self.locked = self.locked.saturating_sub(bytes);
        Ok(0)
    }

    fn notify(&mut self, sys: &System, img: &Image, count: u32, p: u64) -> DsResult {
        self.control(CTRL_NOTIFY)?;
        if count > 4096 {
            return Err(INVALID);
        }
        if count == 0 {
            self.notifications.clear();
            return Ok(0);
        }
        let data = read(img, p, count as usize * 16)?;
        let mut notifications = Vec::with_capacity(count as usize);
        for record in data.as_chunks::<16>().0 {
            let offset = word(record, 0);
            let h = u64::from_le_bytes(record[8..].try_into().unwrap());
            if (offset != u32::MAX && offset >= self.len) || !sys.sync.is_event(h) {
                return Err(INVALID);
            }
            notifications.push((offset, h));
        }
        self.notifications = notifications;
        Ok(0)
    }
}

impl Engine {
    pub(super) fn device(
        &mut self,
        sys: &mut System,
        img: &mut Image,
        base: u64,
        version8: bool,
        op: &str,
        [b, c, d]: [u64; 3],
    ) -> DsResult {
        let dev = self.devices.get_mut(&base).ok_or(INVALID)?;
        if op == "Initialize" {
            if dev.initialized {
                return Err(ALREADY_INITIALIZED);
            }
            self.check_device(sys, img, b)?;
            self.devices.get_mut(&base).unwrap().initialized = true;
            return Ok(0);
        }
        if !dev.initialized {
            return Err(UNINITIALIZED);
        }
        match op {
            "CreateSoundBuffer" | "DuplicateSoundBuffer" => {
                put64(img, c, 0)?;
                let buffer = if op == "CreateSoundBuffer" {
                    if d != 0 {
                        return Err(INVALID);
                    }
                    let desc = read(img, b, 24)?;
                    let (size, flags, bytes) = (word(desc, 0), word(desc, 4), word(desc, 8));
                    if !matches!(size, 24 | 40) {
                        return Err(INVALID);
                    }
                    read(img, b, size as usize)?;
                    let ptr = u64::from_le_bytes(desc[16..24].try_into().unwrap());
                    if flags & PRIMARY != 0 {
                        if ptr != 0 || flags & CTRL_FX != 0 {
                            return Err(INVALID);
                        }
                        if dev.primary != 0 {
                            put64(img, c, dev.primary)?;
                            self.objects.get_mut(&dev.primary).unwrap().add(0);
                            return Ok(0);
                        }
                        let format = Format::primary(self.endpoint.unwrap());
                        Buffer::new(base, flags & !4, format, 65536)
                    } else {
                        if flags & 4 != 0 {
                            return Err(UNSUPPORTED);
                        }
                        let format = Format::parse(img, ptr)?;
                        if !(4..=0x0fff_ffff).contains(&bytes)
                            || version8
                                && flags & CTRL_3D != 0
                                && (format.channels != 1 || flags & 0x40 != 0)
                        {
                            return Err(INVALID);
                        }
                        Buffer::new(base, flags, format, bytes.next_multiple_of(format.stride))
                    }
                } else {
                    let orig = self
                        .buffers
                        .get_mut(&b)
                        .filter(|v| v.owner == base)
                        .ok_or(INVALID)?;
                    if orig.primary() || !orig.effects.is_empty() {
                        return Err(INVALID_CALL);
                    }
                    orig.duplicate()
                };
                return self.new_buffer(sys, img, buffer, c);
            }
            "GetCaps" => {
                let data = output(img, b, 96)?;
                if word(data, 0) < 96 {
                    return Err(INVALID);
                }
                data[4..].fill(0);
                put(data, 4, 0xf1f);
                put(data, 8, 100);
                put(data, 12, MAX_FREQUENCY);
                put(data, 16, 1);
            }
            "Compact" => {
                if dev.level < 2 {
                    return Err(PRIORITY);
                }
            }
            "SetCooperativeLevel" => {
                if !(1..=4).contains(&(c as u32)) {
                    return Err(INVALID);
                }
                dev.level = c as u32;
            }
            "GetSpeakerConfig" => put32(
                img,
                b,
                if self.endpoint.unwrap().channels == 1 {
                    2
                } else {
                    0x140004
                },
            )?,
            "SetSpeakerConfig" => (),
            "VerifyCertification" if version8 => put32(img, b, 1)?,
            _ => return Err(UNSUPPORTED),
        }
        Ok(0)
    }

    fn new_buffer(
        &mut self,
        sys: &mut System,
        img: &mut Image,
        mut buffer: Buffer,
        out: u64,
    ) -> DsResult {
        if self.buffers.len() >= 256
            || buffer.data == 0 && self.storage + buffer.len as usize > 128 << 20
        {
            return Err(NO_MEMORY);
        }
        let primary = buffer.primary();
        let notify = !primary && buffer.flags & CTRL_NOTIFY != 0;
        let spatial = if primary {
            Some(Kind::Listener)
        } else {
            buffer.spatial.as_ref().map(|_| Kind::Source)
        };
        let obj = Identity {
            kind: if primary {
                Kind::Primary
            } else {
                Kind::Secondary
            },
            extra: [notify.then_some(Kind::Notify), spatial],
            refs: [0; 3],
            version8: false,
        };
        let base = self.object(sys, img, obj, BUFFER, out)?;
        if buffer.data == 0 {
            let Ok(data) = sys.alloc(img, buffer.len.into()) else {
                self.release(sys, base);
                put64(img, out, 0)?;
                return Err(NO_MEMORY);
            };
            if buffer.format.bytes == 1 {
                output(img, data, buffer.len as usize)?.fill(128)
            }
            buffer.data = data;
            self.storage += buffer.len as usize;
        }
        if primary {
            self.devices.get_mut(&buffer.owner).unwrap().primary = base
        }
        self.buffers.insert(base, buffer);
        Ok(0)
    }

    pub(super) fn buffer(
        &mut self,
        sys: &mut System,
        img: &mut Image,
        base: u64,
        op: &str,
        cpu: &Cpu,
    ) -> DsResult {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let ep = self.endpoint.ok_or(UNINITIALIZED)?;
        if self.active
            && matches!(
                op,
                "Stop"
                    | "GetCurrentPosition"
                    | "GetStatus"
                    | "Lock"
                    | "Play"
                    | "SetCurrentPosition"
            )
        {
            self.advance(&mut sys.audio, &mut sys.sync, ep.rate);
        }
        let buf = self.buffers.get_mut(&base).ok_or(INVALID)?;
        let dev = self.devices.get_mut(&buf.owner).ok_or(INVALID)?;
        match op {
            "GetCaps" => {
                let caps = output(img, b, 20)?;
                if word(caps, 0) < 20 {
                    return Err(INVALID);
                }
                put(caps, 4, buf.flags | 8);
                put(caps, 8, buf.len);
                caps[12..].fill(0);
            }
            "Initialize" => return Err(ALREADY_INITIALIZED),
            "GetFormat" => return buf.format.get(img, b, c as u32, d),
            "SetFormat" => {
                if !buf.primary() {
                    return Err(INVALID_CALL);
                }
                if dev.level < 2 {
                    return Err(PRIORITY);
                }
                if buf.locked != 0 {
                    return Err(INVALID_CALL);
                }
                let fmt = Format::parse(img, b)?;
                buf.format = fmt;
                buf.frequency = fmt.rate;
                buf.len = 65536 / fmt.stride * fmt.stride;
                output(img, buf.data, buf.len as usize)?.fill(if fmt.bytes == 1 { 128 } else { 0 });
                buf.seek(0, self.queued);
            }
            "GetStatus" => {
                let mut status = if buf.playing {
                    1 | ((buf.looping as u32) << 2)
                } else {
                    0
                };
                if buf.flags & 0x40000 != 0 {
                    status |= 16
                }
                if buf.lost {
                    status |= 2
                }
                put32(img, b, status)?;
            }
            "GetCurrentPosition" => {
                let (play, write) = buf.positions(ep.rate);
                if b != 0 {
                    put32(img, b, play)?
                }
                if c != 0 {
                    put32(img, c, write)?
                }
            }
            "SetCurrentPosition" => {
                if buf.primary() {
                    return Err(INVALID_CALL);
                }
                if b as u32 >= buf.len {
                    return Err(INVALID);
                }
                buf.seek(
                    u64::from(b as u32 / buf.format.stride) * u64::from(ep.rate),
                    self.queued,
                );
            }
            "GetFrequency" => {
                if buf.primary() {
                    buf.control(0x20)?
                }
                put32(img, b, buf.frequency)?;
            }
            "SetFrequency" => {
                if buf.primary() {
                    return Err(NO_CONTROL);
                }
                buf.control(0x20)?;
                let hz = if b as u32 == 0 {
                    buf.format.rate
                } else {
                    b as u32
                };
                if !(100..=MAX_FREQUENCY).contains(&hz) {
                    return Err(INVALID);
                }
                buf.frequency = hz;
            }
            "GetVolume" | "GetPan" | "SetVolume" | "SetPan" => {
                let volume = op.ends_with("Volume");
                buf.control(if volume { 0x80 } else { 0x40 })?;
                let param = if volume {
                    &mut buf.volume
                } else {
                    &mut buf.pan
                };
                if op.starts_with("Get") {
                    put32(img, b, *param as u32)?
                } else {
                    if !(-10000..=if volume { 0 } else { 10000 }).contains(&(b as i32)) {
                        return Err(INVALID);
                    }
                    *param = b as i32;
                    buf.gain = [
                        mixer::gain(buf.volume - buf.pan.max(0)),
                        mixer::gain(buf.volume + buf.pan.min(0)),
                    ];
                    if buf.primary() {
                        dev.gain = buf.gain
                    }
                }
            }
            "SetNotificationPositions" => return buf.notify(sys, img, b as u32, c),
            "Play" => {
                if buf.lost {
                    return Err(LOST);
                }
                if buf.primary() && d & 1 == 0 {
                    return Err(INVALID);
                }
                if d & 2 != 0 {
                    return Err(UNSUPPORTED);
                }
                if !self.active && !sys.audio.open_pcm(DirectSound, ep.rate, ep.channels) {
                    return Err(NO_DRIVER);
                }
                self.active = true;
                buf.play(d & 1 != 0, self.queued, ep.rate);
            }
            "Stop" => {
                buf.stop(&mut sys.sync);
                self.stop_idle(&mut sys.audio);
            }
            "Restore" => {
                if buf.lost {
                    if !sys.audio.open_pcm(DirectSound, ep.rate, ep.channels) {
                        return Err(NO_DRIVER);
                    }
                    if !self.active {
                        sys.audio.close_pcm(DirectSound)
                    }
                    output(img, buf.data, buf.len as usize)?.fill(if buf.format.bytes == 1 {
                        128
                    } else {
                        0
                    });
                    buf.lost = false;
                }
            }
            "Lock" | "Unlock" if buf.primary() && dev.level != 4 => return Err(PRIORITY),
            "Lock" => return buf.lock(img, cpu, ep.rate),
            "Unlock" => return buf.unlock(img, cpu),
            "SetFX" => {
                buf.control(CTRL_FX)?;
                if buf.playing || buf.locked != 0 {
                    return Err(INVALID_CALL);
                }
                return self.set_fx(img, base, b as u32, c, d);
            }
            "AcquireResources" => {
                if b & 1 != 0 {
                    return Err(UNSUPPORTED);
                }
                return effects::acquire(img, c as u32, d, &buf.effects);
            }
            "GetObjectInPath" => return self.get_fx(sys, img, base, cpu),
            _ => return Err(UNSUPPORTED),
        }
        Ok(0)
    }
}
