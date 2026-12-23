use super::*;

impl Emit {
    fn narrow_half(&mut self, width: usize) {
        self.emit(0x0e216802);
        if width == 32 {
            self.emit(0x4e216822);
        }
    }

    fn direct_half_rounding(&mut self, width: usize, mode: u8) {
        // FCVTN yields one of the two adjacent halves in any rounding mode.
        // Compare its exact expansion to the source. Unordered lanes never adjust.
        let (low, high) = match mode {
            1 => (0x6ea0e463, 0x6ea1e484), // rounded > source
            2 => (0x6ea3e403, 0x6ea4e424), // source > rounded
            _ => (0x6ea0ec63, 0x6ea1ec84), // |rounded| > |source|
        };
        self.emit(0x0e217843);
        if width == 32 {
            self.emit(0x4e217844);
        }
        self.emit(low);
        if width == 32 {
            self.emit(high);
        }
        self.emit(0x0e612863);
        if width == 32 {
            self.emit(0x4e612883);
        }
        // Half bits increase with magnitude. For directed +/- infinity the
        // correction reverses sign on negative inputs, including negative zero.
        if mode != 3 {
            self.words
                .extend_from_slice(&[0x4f110444, 0x4f009424, 0x4e241c63]);
        }
        self.emit(if mode == 1 { 0x6e638442 } else { 0x4e638442 });
    }

    pub(super) fn pack_half(&mut self, i: &Instruction) -> Result<()> {
        let width = self.packed_source(i)?;
        let mode = (i.immediate8() & 7).min(4);
        self.narrow_half(width);
        if (1..=3).contains(&mode) {
            self.direct_half_rounding(width, mode);
            if mode == 3 {
                return self.vstore(i, 2, 0, width / 2);
            }
        }
        // Dispatch combines DAZ and FTZ in FPCR.FZ. Only FTZ without DAZ
        // can change directed rounding of tiny inputs. Nearest ignores both.
        self.get(7, 92);
        let skip = self.words.len();
        if mode == 0 {
            self.words.extend_from_slice(&[0xf27304ff, 0x54000000]);
        } else {
            self.words.extend_from_slice(&[0x36780007, 0x37300007]);
        }
        self.emit(0xd53b4405);
        match mode {
            0 => self.emit(0x9268f4a6),
            4 => self.emit(0x9267f8a6),
            _ => {
                self.emit(0x9267f0a6);
                self.emit(if mode == 1 { 0xb26900c6 } else { 0xb26a00c6 });
            }
        }
        self.emit(0xd51b4406);
        self.narrow_half(width);
        self.emit(0xd51b4405);
        let distance = (self.words.len() - skip) as u32;
        if mode != 0 {
            self.words[skip] |= distance << 5;
        }
        self.words[skip + 1] |= (distance - 1) << 5;
        self.vstore(i, 2, 0, width / 2)
    }

    pub(super) fn pack_bfloat(&mut self, i: &Instruction) -> Result<()> {
        let width = self.packed_source(i)?;
        // Integer rounding avoids optional BF16 and dependence on FPCR. Flush
        // denormals to signed zero, quiet NaNs without rounding their payloads.
        self.words
            .extend_from_slice(&[0x4f0767e5, 0x4f03c7e6, 0x4f000427]);
        for src in 0..width as u32 / 16 {
            self.emit(0x4f215403 | (src << 5));
            self.words
                .extend_from_slice(&[0x6ea53464, 0x4ea58c63, 0x4f047403]);
            self.emit(0x4e231c00 | (src << 5) | src);
            // Add 0x7fff plus the low retained bit for ties to even.
            self.emit(0x6f300403 | (src << 5));
            self.words.extend_from_slice(&[0x4e271c63, 0x4ea68463]);
            self.emit(0x4ea08463 | (src << 16));
            self.emit(0x4f025400 | src);
            self.emit(0x6ea41c03 | (src << 5));
            self.emit(0x0f108462 | (src << 30));
        }
        self.vstore(i, 2, 0, 16)
    }

    pub(super) fn expand_half(&mut self, i: &Instruction) -> Result<()> {
        let width = i.op0_register().size();
        let m = i.mnemonic();
        let broadcast = matches!(m, M::Vbcstnesh2ps | M::Vbcstnebf162ps);
        if broadcast {
            self.vector_mem(i, 2, false)?;
            self.access(0x4d40c5a0);
        } else {
            self.packed_source(i)?;
        }
        for half in 0..width as u32 / 16 {
            let src = if broadcast { 0 } else { half };
            if !broadcast || half == 0 {
                match m {
                    M::Vcvtneebf162ps | M::Vbcstnebf162ps => self.emit(0x4f305400 | src << 5 | src),
                    M::Vcvtneobf162ps => {
                        self.emit(0x6f0717e0 | src);
                        self.emit(0x6f0737e0 | src);
                    }
                    _ => {
                        if !broadcast {
                            let odd = u32::from(m == M::Vcvtneoph2ps);
                            self.rr(0x4e401800 | odd << 14, src, src, src);
                        }
                        self.emit(0x0e217800 | src << 5 | src);
                    }
                }
            }
            self.vstore(i, src, half, width)?;
        }
        Ok(())
    }
}
