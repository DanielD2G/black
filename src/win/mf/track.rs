use super::*;
use riff::{Chunks, UNSUPPORTED_FORMAT};

#[derive(Clone)]
pub(super) enum Track {
    Audio(Wave, wave::Format),
    Video(avi::Video),
}

impl Track {
    #[cfg(test)]
    pub(super) fn open(file: Rc<File>) -> Hr<Self> {
        let mut tracks = Self::open_all(file)?;
        if tracks.len() != 1 {
            return Err(UNSUPPORTED_FORMAT);
        }
        Ok(tracks.pop().unwrap())
    }

    pub(super) fn open_all(file: Rc<File>) -> Hr<Vec<Self>> {
        let (form, chunks) = Chunks::open(&file)?;
        match &form {
            b"WAVE" => {
                let wave = Wave::parse(file, chunks)?;
                let current = wave.native;
                Ok(vec![Self::Audio(wave, current)])
            }
            b"AVI " => {
                let (video, audio) = avi::Video::parse(file, chunks, true)?;
                let mut tracks = Vec::with_capacity(1 + usize::from(audio.is_some()));
                tracks.push(Self::Video(video));
                if let Some(wave) = audio {
                    let current = wave.native;
                    tracks.push(Self::Audio(wave, current));
                }
                Ok(tracks)
            }
            _ => Err(UNSUPPORTED_FORMAT),
        }
    }

    pub(super) fn accepts(&self, index: u32) -> bool {
        index == 0
            || matches!(
                (self, index),
                (Self::Audio(..), 0xfffffffd) | (Self::Video(_), 0xfffffffc)
            )
    }

    pub(super) fn file_size(&self) -> u64 {
        match self {
            Self::Audio(w, _) => w.file.len() as u64,
            Self::Video(v) => v.file.len() as u64,
        }
    }

    pub(super) fn frames(&self) -> u64 {
        match self {
            Self::Audio(w, _) => w.frames,
            Self::Video(v) => v.frames(),
        }
    }

    pub(super) fn time(&self, frame: u64) -> u64 {
        match self {
            Self::Audio(w, _) => w.time(frame),
            Self::Video(v) => v.time(frame),
        }
    }

    pub(super) fn seek(&self, ticks: u64) -> u64 {
        match self {
            Self::Audio(w, _) => w.seek(ticks),
            Self::Video(v) => v.seek(ticks),
        }
    }

    pub(super) fn attrs(&self, native: bool) -> Store {
        match self {
            Self::Audio(w, current) => w.attrs(if native { w.native } else { *current }),
            Self::Video(v) => v.attrs(native),
        }
    }

    pub(super) fn negotiate(&mut self, attrs: &Store) -> Hr<()> {
        match self {
            Self::Audio(w, current) => {
                *current = w.negotiate(attrs)?;
                Ok(())
            }
            Self::Video(v) => v.negotiate(attrs),
        }
    }

    pub(super) fn packet_start(&self, frame: u64) -> u64 {
        match self {
            Self::Audio(w, current) => w.packet_start(frame, *current),
            Self::Video(_) => frame,
        }
    }

    pub(super) fn packet(&self, frame: u64) -> (u32, u32) {
        match self {
            Self::Audio(w, current) => w.packet(frame, *current),
            Self::Video(v) => (1, v.len()),
        }
    }

    pub(super) fn read(
        &self,
        frame: u64,
        count: u32,
        dst: &mut [u8],
        scratch: &mut Vec<u8>,
    ) -> Hr<()> {
        match self {
            Self::Audio(w, current) => w.read(frame, count, *current, dst, scratch),
            Self::Video(v) => v.read(frame, dst, scratch),
        }
    }
}
