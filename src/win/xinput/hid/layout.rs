use super::{AXES, DESCRIPTOR, Image, Layout, Result, put};

impl Layout {
    pub(super) fn descriptor(self) -> u64 {
        match self {
            Self::Black => DESCRIPTOR,
            Self::Ds4Usb => u64::from_le_bytes(*b"Black4U1"),
            Self::Ds5Usb => u64::from_le_bytes(*b"Black5U1"),
            Self::Ds4Bt => u64::from_le_bytes(*b"Black4B1"),
            Self::Ds5Bt => u64::from_le_bytes(*b"Black5B1"),
            Self::Compact => u64::from_le_bytes(*b"BlackCB1"),
        }
    }

    pub(super) fn read(img: &Image, addr: u64) -> Option<Self> {
        let code = img.read64(addr).ok()?;
        [
            Self::Black,
            Self::Ds4Usb,
            Self::Ds5Usb,
            Self::Ds4Bt,
            Self::Ds5Bt,
            Self::Compact,
        ]
        .into_iter()
        .find(|l| l.descriptor() == code)
    }

    pub(super) fn buttons(self) -> u16 {
        if self.dualsense() { 15 } else { 14 }
    }

    pub(super) fn axes(self) -> &'static [u8] {
        if self == Self::Black {
            &AXES
        } else {
            &[0x30, 0x31, 0x32, 0x35, 0x33, 0x34, 0x39]
        }
    }

    pub(super) fn count(self) -> u16 {
        self.buttons() + self.axes().len() as u16
    }

    pub(super) fn width(self, axis: usize) -> u8 {
        match (self, axis) {
            (Self::Black, 0..4) => 16,
            (_, 6) => 4,
            _ => 8,
        }
    }

    fn offset(self, axis: usize) -> usize {
        if self == Self::Black {
            return if axis < 4 {
                3 + axis * 2
            } else {
                11 + axis - 4
            };
        }
        match axis {
            0..4 => self.start() + axis,
            4 | 5 => self.trigger() + axis - 4,
            _ => self.hat(),
        }
    }

    pub(super) fn axis(self, data: &[u8], axis: usize) -> u16 {
        let offset = self.offset(axis);
        match self.width(axis) {
            16 => u16::from_le_bytes([data[offset], data[offset + 1]]),
            4 => u16::from(data[offset] & 15),
            _ => u16::from(data[offset]),
        }
    }

    pub(super) fn set_axis(
        self,
        img: &mut Image,
        addr: u64,
        axis: usize,
        value: u64,
    ) -> Result<()> {
        let out = addr + self.offset(axis) as u64;
        match self.width(axis) {
            16 => put(img, out, &(value as u16).to_le_bytes()),
            4 => {
                let at = img.writable(out, 1)?;
                img.mem[at] = img.mem[at] & 0xf0 | value as u8 & 15;
                Ok(())
            }
            _ => put(img, out, &[value as u8]),
        }
    }

    pub(super) fn bits(self, data: &[u8]) -> u16 {
        if self == Self::Black {
            u16::from_le_bytes([data[1], data[2]]) & 0x3fff
        } else {
            let p = self.hat();
            let bits = u16::from(data[p] >> 4)
                | u16::from(data[p + 1]) << 4
                | u16::from(data[p + 2]) << 12;
            bits & ((1u16 << self.buttons()) - 1)
        }
    }

    pub(super) fn set_bits(self, img: &mut Image, addr: u64, bits: u16) -> Result<()> {
        if self == Self::Black {
            let p = img.writable(addr + 1, 2)?;
            let keep = img.mem[p + 1] & 0xc0;
            img.mem[p..p + 2].copy_from_slice(&bits.to_le_bytes());
            img.mem[p + 1] |= keep;
        } else {
            let p = img.writable(addr + self.hat() as u64, 3)?;
            let mask = (1u8 << (self.buttons() - 12)) - 1;
            img.mem[p] = img.mem[p] & 15 | (bits as u8) << 4;
            img.mem[p + 1] = (bits >> 4) as u8;
            img.mem[p + 2] = img.mem[p + 2] & !mask | (bits >> 12) as u8 & mask;
        }
        Ok(())
    }
}
