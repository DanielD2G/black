use super::*;

pub(super) const BAD_FILE: u64 = 0xc00d36be;
pub(super) const UNSUPPORTED_FORMAT: u64 = 0xc00d36c4;

pub(super) fn word(data: &[u8], i: usize) -> u32 {
    u32::from(u16::from_le_bytes(data[i..i + 2].try_into().unwrap()))
}

pub(super) fn dword(data: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(data[i..i + 4].try_into().unwrap())
}

pub(super) struct Chunks {
    pos: usize,
    pub(super) end: usize,
    remaining: usize,
}

pub(super) struct Chunk {
    pub(super) id: [u8; 4],
    pub(super) start: usize,
    pub(super) len: usize,
}

impl Chunk {
    pub(super) fn prefix<const N: usize>(&self, file: &File) -> Hr<[u8; N]> {
        if self.len < N {
            return Err(BAD_FILE);
        }
        let mut buf = [0; N];
        file.read(self.start, &mut buf)?;
        Ok(buf)
    }

    pub(super) fn list(&self, file: &File) -> Hr<([u8; 4], Chunks)> {
        self.list_with(|pos, dst| file.read(pos, dst))
    }

    pub(super) fn list_with(
        &self,
        read: impl FnOnce(usize, &mut [u8]) -> Hr<()>,
    ) -> Hr<([u8; 4], Chunks)> {
        if self.len < 4 {
            return Err(BAD_FILE);
        }
        let mut id = [0; 4];
        read(self.start, &mut id)?;
        Ok((
            id,
            Chunks {
                pos: self.start + 4,
                end: self.start + self.len,
                remaining: if &id == b"movi" { 1 << 19 } else { 4096 },
            },
        ))
    }
}

impl Chunks {
    pub(super) fn open(file: &File) -> Hr<([u8; 4], Self)> {
        let mut header = [0; 12];
        file.read(0, &mut header)?;
        if &header[..4] != b"RIFF" {
            return Err(UNSUPPORTED_FORMAT);
        }
        let end = 8 + dword(&header, 4) as usize;
        if end > file.len() || end < 12 {
            return Err(BAD_FILE);
        }
        Ok((
            header[8..].try_into().unwrap(),
            Self {
                pos: 12,
                end,
                remaining: 4096,
            },
        ))
    }

    pub(super) fn next(&mut self, file: &File) -> Hr<Option<Chunk>> {
        self.next_with(|pos, dst| file.read(pos, dst))
    }

    pub(super) fn next_with(
        &mut self,
        read: impl FnOnce(usize, &mut [u8]) -> Hr<()>,
    ) -> Hr<Option<Chunk>> {
        if self.pos == self.end {
            return Ok(None);
        }
        if self.remaining == 0 || self.pos + 8 > self.end {
            return Err(BAD_FILE);
        }
        self.remaining -= 1;
        let mut bytes = [0; 8];
        read(self.pos, &mut bytes)?;
        let start = self.pos + 8;
        let len = dword(&bytes, 4) as usize;
        self.pos = start + len;
        if self.pos > self.end {
            return Err(BAD_FILE);
        }
        if self.pos < self.end {
            self.pos += len & 1;
        }
        Ok(Some(Chunk {
            id: bytes[..4].try_into().unwrap(),
            start,
            len,
        }))
    }
}
