use super::*;

#[derive(Default)]
pub(super) struct Graph {
    pub(super) video: Option<Video>,
    pub(super) clock: Option<u64>,
    pub(super) position: u64,
    pub(super) stop: u64,
    paused: Option<Vec<u8>>,
}

fn media_error(hr: u64) -> u64 {
    match hr {
        0xc00d36be => BAD_FILE,
        0xc00d36c4 | 0xc00d36c3 => UNSUPPORTED_STREAM,
        _ => hr,
    }
}

impl Graph {
    pub(super) fn media(&self) -> Hr<&Video> {
        self.video.as_ref().ok_or(NOT_CONNECTED)
    }

    pub(super) fn duration(&self) -> Hr {
        let video = self.media()?;
        Ok(video.time(video.frames()))
    }

    fn snapshot(&self, position: u64) -> Hr<Vec<u8>> {
        let video = self.media()?;
        let index = video.seek(position);
        if index == video.frames() {
            return Ok(Vec::new());
        }
        video.dib(index).map_err(media_error)
    }

    pub(super) fn seek(&mut self, position: u64, stop: u64) -> Hr {
        if self.paused.is_some() && position != self.position {
            self.paused = Some(self.snapshot(position)?);
        }
        self.position = position;
        self.stop = stop;
        Ok(0)
    }

    pub(super) fn video_call(&self, img: &mut Image, cpu: &Cpu, op: &str) -> Hr {
        let [b, c, d] = [cpu.gpr[2], cpu.gpr[8], cpu.gpr[9]];
        let video = self.media()?;
        let (width, height) = video.dimensions();
        match op {
            "get_AvgTimePerFrame" => put64(img, b, video.seconds_per_frame().to_bits()),
            "get_BitRate" => put32(
                img,
                b,
                (f64::from(video.len()) * 8.0 / video.seconds_per_frame()) as u32,
            ),
            "get_VideoWidth" | "get_SourceWidth" | "get_DestinationWidth" => put32(img, b, width),
            "get_VideoHeight" | "get_SourceHeight" | "get_DestinationHeight" => {
                put32(img, b, height)
            }
            "get_SourceTop" | "get_SourceLeft" | "get_DestinationTop" | "get_DestinationLeft" => {
                put32(img, b, 0)
            }
            "GetVideoSize" => {
                put32(img, b, width)?;
                put32(img, c, height)
            }
            "GetPreferredAspectRatio" => {
                let (mut a, mut r) = (width, height);
                while r != 0 {
                    (a, r) = (r, a % r);
                }
                put32(img, b, width / a)?;
                put32(img, c, height / a)
            }
            "GetSourcePosition" | "GetDestinationPosition" => {
                let end = arg(img, cpu, 5)?;
                put32(img, b, 0)?;
                put32(img, c, 0)?;
                put32(img, d, width)?;
                put32(img, end, height)
            }
            "GetVideoPaletteEntries" => Err(0x80040220),
            "IsUsingDefaultSource" | "IsUsingDefaultDestination" => Ok(0),
            "GetCurrentImage" => {
                if c == 0 {
                    return put32(img, b, 40 + video.len());
                }
                let size = i32::from_le_bytes(read(img, b, 4)?.try_into().unwrap());
                let image = self.paused.as_ref().ok_or(NOT_PAUSED)?;
                if image.is_empty() {
                    return Err(0x8000ffff);
                }
                if size < image.len() as i32 {
                    return Err(OUT_OF_MEMORY);
                }
                out(img, c, image.len())?.copy_from_slice(image);
                Ok(0)
            }
            _ => Err(NOT_IMPL),
        }
    }
}

impl System {
    fn dshow_set_clock(&mut self, base: u64, clock: Option<u64>) -> Hr {
        let old = std::mem::replace(&mut self.dshow.graph(base)?.clock, clock);
        if let Some(old) = old {
            self.dshow_release(old)?;
        }
        Ok(0)
    }

    pub(super) fn dshow_graph(
        &mut self,
        img: &mut Image,
        cpu: &Cpu,
        base: u64,
        interface: Interface,
        op: &str,
    ) -> Hr {
        let [b, c] = [cpu.gpr[2], cpu.gpr[8]];
        match op {
            "GetClassID" => {
                out(img, b, 16)?.copy_from_slice(&self.dshow.objects[&base].cls);
                Ok(0)
            }
            "SetDefaultSyncSource" => {
                let ptr = self.dshow_new(img, CLASS_CLOCK, IID_CLOCK, false)?;
                self.dshow_set_clock(base, Some(self.dshow.get(ptr)?.0))
            }
            "SetSyncSource" => {
                let clock = if b == 0 {
                    None
                } else {
                    let (ptr, i) = self.dshow.get(b)?;
                    if i != Interface::Clock {
                        return Err(NO_INTERFACE);
                    }
                    self.dshow.retain(ptr)?;
                    Some(ptr)
                };
                self.dshow_set_clock(base, clock)
            }
            "GetSyncSource" => {
                put64(img, b, 0)?;
                if let Some(clock) = self.dshow.graph(base)?.clock {
                    self.dshow.retain(clock)?;
                    put64(img, b, Interface::Clock.address(clock))?;
                }
                Ok(0)
            }
            "RenderFile" => {
                if interface == Interface::Builder && c != 0 {
                    return Err(INVALID);
                }
                let graph = self.dshow.graph(base)?;
                if graph.paused.is_some() {
                    return Err(NOT_STOPPED);
                }
                if graph.video.is_some() {
                    return Err(NOT_IMPL);
                }
                let video = self.open_local_video(img, b).map_err(media_error)?;
                let graph = self.dshow.graph(base)?;
                graph.stop = video.time(video.frames());
                graph.video = Some(video);
                Ok(0)
            }
            "Run" => Err(NOT_IMPL),
            "Pause" => {
                let used: usize = self
                    .dshow
                    .objects
                    .values()
                    .filter_map(|obj| match &obj.kind {
                        Kind::Graph(g) if g.paused.is_some() => {
                            g.video.as_ref().map(|v| v.len() as usize)
                        }
                        _ => None,
                    })
                    .sum();
                let graph = self.dshow.graph(base)?;
                if graph.paused.is_none() {
                    if used + graph.media()?.len() as usize > 128 << 20 {
                        return Err(OUT_OF_MEMORY);
                    }
                    graph.paused = Some(graph.snapshot(graph.position)?);
                }
                Ok(0)
            }
            "Stop" | "StopWhenReady" => {
                self.dshow.graph(base)?.paused = None;
                Ok(0)
            }
            "GetState" => put32(img, c, self.dshow.graph(base)?.paused.is_some() as u32),
            _ => Err(NOT_IMPL),
        }
    }
}
