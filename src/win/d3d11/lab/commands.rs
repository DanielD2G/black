use super::super::{
    Attribute, Binding,
    draw::DrawRange,
    geometry::{Index, STREAMS, Stream},
    material::Material,
};
use super::*;
use std::collections::HashMap;

pub(in crate::win::d3d11) struct Client {
    link: Link,
    #[cfg(black_mac_vulkan)]
    profile: Option<Box<profile::Profile>>,
    batch: Vec<u8>,
    sequence: u32,
    draws: usize,
    active: u32,
    shaders: HashMap<u64, u32>,
    next_shader: u32,
    opened: Instant,
    first: Option<Instant>,
    reads: u64,
    read_bytes: u64,
    last_dispatch: usize,
    dispatches: u64,
    dispatch_records: u64,
    kernels: u32,
    next_query: u32,
    polls: u64,
    ready: u64,
    frame_queries: Vec<(u64, u32)>,
    prefetched: u64,
    #[cfg(black_mac_vulkan)]
    single_query: bool,
    #[cfg(black_mac_vulkan)]
    single_dispatch: bool,
}

fn words(out: &mut Vec<u8>, args: &[u32]) {
    for &arg in args {
        out.extend_from_slice(&arg.to_le_bytes());
    }
}

fn extend_dispatch(
    last: &mut [u8],
    program: u32,
    groups: [u32; 3],
    ids: &[u32],
    limit: u32,
) -> bool {
    if last.len() != 20 + 4 * ids.len()
        || word(last, 0) >= limit
        || word(last, 4) != program
        || groups
            .into_iter()
            .enumerate()
            .any(|(i, n)| word(last, 8 + i * 4) != n)
        || ids
            .iter()
            .enumerate()
            .any(|(i, &id)| word(last, 20 + i * 4) != id)
    {
        return false;
    }
    let next = word(last, 0) + 1;
    put(last, 0, next);
    true
}

impl Client {
    pub(in crate::win::d3d11) fn open(folder: OsString) -> Result<(Box<Self>, Option<BlackPad>)> {
        let opened = Instant::now();
        let mut link =
            publish(Path::new(&folder)).map_err(|e| format!("Black display authorization: {e}"))?;
        let mut setup = [0; 8];
        put(&mut setup, 0, SETUP);
        put(&mut setup, 4, INITIAL_INPUT);
        link.send(&setup).map_err(|e| e.to_string())?;
        let pad = read_ack(&mut link, 0)?;
        let mut batch = Vec::with_capacity(MAX);
        append(&mut batch, [BATCH, 1]);
        let client = Box::new(Self {
            link,
            #[cfg(black_mac_vulkan)]
            profile: profile::Profile::open(),
            batch,
            sequence: 1,
            draws: 0,
            active: 0,
            shaders: HashMap::new(),
            next_shader: 0,
            opened,
            first: None,
            reads: 0,
            read_bytes: 0,
            last_dispatch: 0,
            dispatches: 0,
            dispatch_records: 0,
            kernels: 0,
            next_query: 0,
            polls: 0,
            ready: 0,
            frame_queries: Vec::new(),
            prefetched: 0,
            #[cfg(black_mac_vulkan)]
            single_query: std::env::var_os("BLACK_LAB_SINGLE_QUERY").is_some(),
            #[cfg(black_mac_vulkan)]
            single_dispatch: std::env::var_os("BLACK_LAB_SINGLE_DISPATCH").is_some(),
        });
        Ok((client, pad))
    }

    fn send(&mut self, payload: Option<&[u8]>) -> Result<()> {
        let bytes = payload.unwrap_or(&self.batch);
        #[cfg(black_mac_vulkan)]
        let start = self.profile.as_ref().map(|_| Instant::now());
        self.link
            .send(bytes)
            .map_err(|e| format!("display send: {e}"))?;
        #[cfg(black_mac_vulkan)]
        if let (Some(p), Some(start)) = (&mut self.profile, start) {
            p.send += start.elapsed();
            p.bytes += bytes.len();
        }
        Ok(())
    }

    fn send_batch(&mut self, tag: u32) -> Result<()> {
        put(&mut self.batch, 0, tag);
        self.send(None)?;
        self.last_dispatch = 0;
        self.batch.truncate(8);
        put(&mut self.batch, 0, BATCH);
        Ok(())
    }
    pub(in crate::win::d3d11) fn record(
        &mut self,
        op: u32,
        args: &[u32],
        payload: &[u8],
    ) -> Result<()> {
        #[cfg(black_mac_vulkan)]
        let start = self.profile.as_ref().map(|p| (Instant::now(), p.send));
        let result = self.encode(op, args, payload);
        #[cfg(black_mac_vulkan)]
        if let (Some(p), Some((start, sent))) = (&mut self.profile, start) {
            p.encode += start.elapsed().saturating_sub(p.send - sent);
        }
        result
    }

    fn encode(&mut self, op: u32, args: &[u32], payload: &[u8]) -> Result<()> {
        if args.len() > MAX_ARGS || payload.len() > MAX_PAYLOAD {
            return Err("D3D11 display command exceeds limits".into());
        }
        self.last_dispatch = 0;
        let size = args.len() * 4 + payload.len();
        if self.batch.len() + 8 + size > MAX {
            if self.batch.len() > 8 {
                self.send_batch(BATCH)?;
            }
            if size + 16 > MAX {
                append(&mut self.batch, [op, payload.len() as u32]);
                words(&mut self.batch, args);
                self.send_batch(LARGE)?;
                for chunk in payload.chunks(MAX) {
                    self.send(Some(chunk))?;
                }
                return Ok(());
            }
        }
        append(&mut self.batch, [op, size as u32]);
        words(&mut self.batch, args);
        self.batch.extend_from_slice(payload);
        Ok(())
    }

    pub(in crate::win::d3d11) fn offscreen(&mut self, w: u32, h: u32, format: u32) -> Result<()> {
        self.record(OFFSCREEN, &[w, h, format], &[])
    }
    pub(in crate::win::d3d11) fn target(
        &mut self,
        width: u32,
        height: u32,
        count: u32,
    ) -> Result<()> {
        self.record(TARGET, &[width, height, count], &[])
    }
    pub(in crate::win::d3d11) fn shader(
        &mut self,
        ptr: u64,
        stage: dxbc::Stage,
        code: &[u8],
    ) -> Result<()> {
        self.next_shader = self
            .next_shader
            .checked_add(1)
            .ok_or("display shader overflow")?;
        self.record(
            SHADER,
            &[self.next_shader, u32::from(stage == dxbc::Stage::Pixel)],
            code,
        )?;
        self.shaders.insert(ptr, self.next_shader);
        Ok(())
    }
    pub(in crate::win::d3d11) fn drop_shader(&mut self, ptr: u64) -> Result<()> {
        if let Some(id) = self.shaders.remove(&ptr) {
            self.record(DROP_SHADER, &[id], &[])?;
        }
        Ok(())
    }
    pub(in crate::win::d3d11) fn compute(&mut self, id: u32, code: &[u8]) -> Result<()> {
        self.record(COMPUTE, &[id], code)?;
        self.kernels += 1;
        Ok(())
    }
    pub(in crate::win::d3d11) fn drop_compute(&mut self, id: u32) -> Result<()> {
        self.record(DROP_COMPUTE, &[id], &[])
    }
    pub(in crate::win::d3d11) fn dispatch(
        &mut self,
        program: u32,
        threads: [u32; 3],
        groups: [u32; 3],
        ids: &[u32],
    ) -> Result<()> {
        self.dispatches += 1;
        if self.last_dispatch != 0
            && extend_dispatch(
                &mut self.batch[self.last_dispatch..],
                program,
                groups,
                ids,
                repeat_limit(threads, groups),
            )
        {
            return Ok(());
        }
        let mut args = [0; 69];
        args[..5].copy_from_slice(&[1, program, groups[0], groups[1], groups[2]]);
        let n = 5 + ids.len();
        args[5..n].copy_from_slice(ids);
        self.record(DISPATCH, &args[..n], &[])?;
        self.dispatch_records += 1;
        #[cfg(black_mac_vulkan)]
        if self.single_dispatch {
            return Ok(());
        }
        self.last_dispatch = self.batch.len() - 4 * n;
        Ok(())
    }
    pub(in crate::win::d3d11) fn program(
        &mut self,
        id: u32,
        bound: [u64; 3],
        attrs: &[Attribute],
    ) -> Result<()> {
        let mut args = [0; 3 + 5 * 16];
        let lookup = |ptr| {
            self.shaders
                .get(&ptr)
                .copied()
                .ok_or("missing display shader")
        };
        args[..3].copy_from_slice(&[id, lookup(bound[0])?, lookup(bound[1])?]);
        if attrs.len() > 16 {
            return Err("display layout".into());
        }
        for (out, a) in args[3..].as_chunks_mut::<5>().0.iter_mut().zip(attrs) {
            out.copy_from_slice(&[a.location, a.offset, a.format, a.slot, a.rate]);
        }
        self.record(PROGRAM, &args[..3 + attrs.len() * 5], &[])
    }
    pub(in crate::win::d3d11) fn select(&mut self, id: u32) {
        self.active = id;
    }
    pub(in crate::win::d3d11) fn drop_program(&mut self, id: u32) -> Result<()> {
        self.record(DROP_PROGRAM, &[id], &[])
    }
    pub(in crate::win::d3d11) fn clear(&mut self, rgba: [f32; 4]) -> Result<()> {
        if !rgba.iter().all(|v| v.is_finite()) {
            return Err("invalid clear".into());
        }
        self.record(CLEAR, &rgba.map(f32::to_bits), &[])
    }
    pub(in crate::win::d3d11) fn draw(
        &mut self,
        viewport: [f32; 6],
        (streams, index): (&[Stream; STREAMS], Index),
        bindings: &[Binding],
        material: &mut Material,
        range: DrawRange,
    ) -> Result<()> {
        if self.draws >= MAX_DRAWS || self.active == 0 {
            return Err("unsupported display draw state".into());
        }
        let mut args = [0; MAX_ARGS];
        args[..6].copy_from_slice(&[
            self.active,
            0,
            range.first,
            range.count,
            range.instances,
            range.instance_start,
        ]);
        if let Some(base) = range.base {
            args[6..10].copy_from_slice(&[index.id, index.offset, index.format, base as u32]);
        }
        args[10..DRAW_HEAD].copy_from_slice(&viewport.map(f32::to_bits));
        let mut pos = DRAW_HEAD;
        for (i, s) in streams.iter().enumerate() {
            if s.id != 0 {
                args[1] |= 1 << i;
                args[pos..pos + 3].copy_from_slice(&[s.id, s.offset, s.stride]);
                pos += 3;
            }
        }
        if !bindings.is_empty() {
            material.graphics_bindings(
                std::ptr::null_mut(),
                bindings,
                (&mut args[pos..pos + 64]).try_into().unwrap(),
                Some(self),
            )?;
            pos += bindings.len();
        }
        self.draws += 1;
        self.record(DRAW, &args[..pos], &[])
    }
    pub(in crate::win::d3d11) fn readback(
        &mut self,
        id: u32,
        wait: bool,
        out: &mut [u8],
    ) -> Result<bool> {
        if out.is_empty() || out.len() > MAX_PAYLOAD {
            return Err("invalid D3D11 display read size".into());
        }
        if self.batch.len() > 8 {
            self.send_batch(BATCH)?;
        }
        append(&mut self.batch, [id, u32::from(wait), out.len() as u32]);
        self.send_batch(READBACK)?;
        let mut ack = [0; 20];
        let n = self.link.recv(&mut ack).map_err(|e| e.to_string())?;
        if n != 20
            || word(&ack, 0) != READBACK
            || word(&ack, 4) != self.sequence
            || word(&ack, 8) != id
            || word(&ack, 12) > 1
            || word(&ack, 16) as usize != out.len()
        {
            return Err("invalid D3D11 display read reply".into());
        }
        if word(&ack, 12) == 0 {
            return if wait {
                Err("incomplete blocking display read".into())
            } else {
                Ok(false)
            };
        }
        for chunk in out.chunks_mut(MAX) {
            if self.link.recv(chunk).map_err(|e| e.to_string())? != chunk.len() {
                return Err("truncated display read".into());
            }
        }
        self.reads += 1;
        self.read_bytes += out.len() as u64;
        Ok(true)
    }
    pub(in crate::win::d3d11) fn create_query(&mut self, kind: u32) -> Result<u32> {
        let id = self
            .next_query
            .checked_add(1)
            .ok_or("D3D11 query ID overflow")?;
        self.record(CREATE_QUERY, &[id, kind], &[])?;
        self.next_query = id;
        Ok(id)
    }
    pub(in crate::win::d3d11) fn forget_query(&mut self, id: u32) {
        if let Some(i) = self.frame_queries.iter().position(|&(_, key)| key == id) {
            self.frame_queries.swap_remove(i);
        }
    }
    pub(in crate::win::d3d11) fn mark_query(
        &mut self,
        ptr: u64,
        id: u32,
        begin: bool,
    ) -> Result<()> {
        self.record(MARK_QUERY, &[id, begin.into()], &[])?;
        #[cfg(black_mac_vulkan)]
        if self.single_query {
            return Ok(());
        }
        self.forget_query(id);
        if !begin && self.frame_queries.len() < FRAME_QUERIES {
            self.frame_queries.push((ptr, id));
        }
        Ok(())
    }
    pub(in crate::win::d3d11) fn poll(&mut self, id: u32, flags: u32) -> Result<(i32, [u64; 2])> {
        if self.batch.len() + 8 > MAX {
            self.send_batch(BATCH)?;
        }
        append(&mut self.batch, [id, flags]);
        self.send_batch(POLL)?;
        self.polls += 1;
        let mut reply = [0; QUERY_REPLY];
        let n = self.link.recv(&mut reply).map_err(|e| e.to_string())?;
        let status = word(&reply, 12) as i32;
        if n != QUERY_REPLY
            || word(&reply, 0) != POLL
            || word(&reply, 4) != self.sequence
            || word(&reply, 8) != id
            || !matches!(status, 0 | 1 | -4)
        {
            return Err("invalid D3D11 query response".into());
        }
        if status == 0 {
            self.ready += 1;
            self.forget_query(id);
        }
        Ok((
            status,
            [
                u64::from_le_bytes(reply[16..24].try_into().unwrap()),
                u64::from_le_bytes(reply[24..].try_into().unwrap()),
            ],
        ))
    }
    pub(in crate::win::d3d11) fn reset(&mut self) -> Result<()> {
        self.send_batch(RESET)?;
        self.frame_queries.clear();
        self.active = 0;
        self.shaders.clear();
        self.draws = 0;
        Ok(())
    }
    pub(in crate::win::d3d11) fn flush(&mut self) -> Result<()> {
        self.record(FLUSH, &[], &[])?;
        self.send_batch(BATCH)
    }
    fn timed_frame(
        &mut self,
        mut cache: impl FnMut(u64, u32, [u64; 2]) -> Result<()>,
    ) -> Result<Option<BlackPad>> {
        let count = self.frame_queries.len();
        if self.batch.len() + 4 * (count + 1) > MAX {
            self.send_batch(BATCH)?;
        }
        for &(_, id) in &self.frame_queries {
            append(&mut self.batch, [id]);
        }
        append(&mut self.batch, [count as u32]);
        self.send_batch(TIMED_FRAME)?;
        let mut reply = [0; 24 + FRAME_QUERIES * 16];
        #[cfg(black_mac_vulkan)]
        let start = self.profile.as_ref().map(|_| Instant::now());
        let n = self.link.recv(&mut reply).map_err(|e| e.to_string())?;
        #[cfg(black_mac_vulkan)]
        if let (Some(p), Some(start)) = (&mut self.profile, start) {
            p.wait += start.elapsed();
        }
        if n != 24 + 16 * count {
            return Err("invalid timed frame response".into());
        }
        let pad = feedback(&reply[..24], self.sequence)?;
        for ((ptr, id), data) in self
            .frame_queries
            .drain(..)
            .zip(reply[24..n].as_chunks::<16>().0)
        {
            let ticks = [
                u64::from_le_bytes(data[..8].try_into().unwrap()),
                u64::from_le_bytes(data[8..].try_into().unwrap()),
            ];
            cache(ptr, id, ticks)?;
        }
        self.prefetched += count as u64;
        Ok(pad)
    }

    pub(in crate::win::d3d11) fn present(
        &mut self,
        cache: impl FnMut(u64, u32, [u64; 2]) -> Result<()>,
    ) -> Result<Option<BlackPad>> {
        let pad = if self.frame_queries.is_empty() {
            self.send_batch(FRAME)?;
            #[cfg(black_mac_vulkan)]
            let start = self.profile.as_ref().map(|_| Instant::now());
            let pad = read_ack(&mut self.link, self.sequence)?;
            #[cfg(black_mac_vulkan)]
            if let (Some(p), Some(start)) = (&mut self.profile, start) {
                p.wait += start.elapsed();
            }
            pad
        } else {
            self.timed_frame(cache)?
        };
        #[cfg(black_mac_vulkan)]
        if let Some(p) = &mut self.profile {
            p.draws += self.draws;
            p.frame();
        }
        self.sequence = self.sequence.checked_add(1).ok_or("display sequence")?;
        put(&mut self.batch, 4, self.sequence);
        self.draws = 0;
        self.first.get_or_insert_with(Instant::now);
        Ok(pad)
    }
    pub(in crate::win::d3d11) fn finish(&mut self) -> Result<String> {
        let n = self.sequence - 1;
        #[cfg(black_mac_vulkan)]
        if let Some(p) = &self.profile {
            p.report("guest", n);
        }
        let fps = match self.first {
            Some(first) => f64::from(n - 1) / first.elapsed().as_secs_f64(),
            None if self.reads > 0 || self.ready > 0 => 0.,
            None => return Err("missing frames".into()),
        };
        if self.batch.len() > 8 {
            self.send_batch(BATCH)?;
        }
        self.send_batch(FINISH)?;
        read_ack(&mut self.link, self.sequence)?;
        let mut report = format!(
            "frames={n} fps={fps:.2} first_us={} readbacks={} readback_bytes={}",
            self.first
                .map_or(0, |first| first.duration_since(self.opened).as_micros()),
            self.reads,
            self.read_bytes
        );
        if self.kernels != 0 {
            report.push_str(&format!(
                "\ncompute11 programs={} dispatches={} records={}",
                self.kernels, self.dispatches, self.dispatch_records
            ));
        }
        if self.next_query != 0 {
            report.push_str(&format!(
                "\nquery11 objects={} polls={} ready={} prefetched={}",
                self.next_query, self.polls, self.ready, self.prefetched
            ));
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispatches_only_group_exact_matches_within_work_budget() {
        let mut record = vec![0u8];
        append(&mut record, [1, 3, 2, 4, 1, 12, 350, 9]);
        let data = &mut record[1..];
        for (id, groups, ids) in [
            (4, [2, 4, 1], &[12, 350, 9][..]),
            (3, [2, 5, 1], &[12, 350, 9]),
            (3, [2, 4, 1], &[12, 351, 9]),
            (3, [2, 4, 1], &[12, 350]),
        ] {
            assert!(!extend_dispatch(data, id, groups, ids, 256));
        }
        assert_eq!(word(data, 0), 1);
        let limit = repeat_limit([8, 8, 8], [128, 128, 4]);
        assert_eq!(limit, 2);
        assert!(extend_dispatch(data, 3, [2, 4, 1], &[12, 350, 9], limit));
        assert!(!extend_dispatch(data, 3, [2, 4, 1], &[12, 350, 9], limit));
        assert_eq!(word(data, 0), 2);
        assert_eq!(repeat_limit([8, 8, 1], [4, 2, 1]), 256);
    }
}
