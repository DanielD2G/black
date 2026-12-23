//! Keep the words which run next to each other. A block carries exits nobody
//! has linked yet, slow lookups and side exits: about a third of its words,
//! which would take room in every line, page and prefetch of the hot path.
//! They go to the end of the same mapping, in reach of any branch.
use std::ops::Range;

/// How far apart both parts may end up, for TBZ and its 14 bits.
pub(super) const REACH: usize = 32 << 10;

pub(super) struct Layout {
    /// The new place of every word, counted over both parts.
    at: Vec<usize>,
    /// Words in the hot part.
    pub split: usize,
}

// The immediate of a relative instruction: width, position.
fn field(w: u32) -> Option<(u32, u32)> {
    match w {
        _ if w & 0x7c00_0000 == 0x1400_0000 => Some((26, 0)), // B, BL
        _ if w & 0xff00_0010 == 0x5400_0000 => Some((19, 5)), // B.cond
        _ if w & 0x7e00_0000 == 0x3400_0000 => Some((19, 5)), // CBZ, CBNZ
        _ if w & 0x3b00_0000 == 0x1800_0000 => Some((19, 5)), // LDR (literal)
        _ if w & 0x7e00_0000 == 0x3600_0000 => Some((14, 5)), // TBZ, TBNZ
        _ => None,
    }
}

const fn adr(w: u32) -> bool {
    w & 0x9f00_0000 == 0x1000_0000
}

/// Signed distance in words.
fn distance(w: u32) -> Option<i64> {
    let signed = |v: u32, bits: u32| i64::from((v << (32 - bits)) as i32 >> (32 - bits));
    if adr(w) {
        // The low two bits of a byte distance are zero between words.
        return Some(signed(w >> 5, 19));
    }
    let (width, pos) = field(w)?;
    Some(signed(w >> pos, width))
}

fn aim(w: u32, words: i64) -> u32 {
    let (width, pos) = if adr(w) { (19, 5) } else { field(w).unwrap() };
    let half = 1 << (width - 1);
    assert!((-half..half).contains(&words), "block part out of reach");
    let mask = ((1u64 << width) - 1) as u32;
    w & !(mask << pos) | (words as u32 & mask) << pos
}

/// Nothing falls through from here.
#[cfg(any(test, debug_assertions))]
fn ends(w: u32) -> bool {
    w & 0xfc00_0000 == 0x1400_0000 || matches!(w & 0xffff_fc1f, 0xd61f_0000 | 0xd65f_0000)
}

impl Layout {
    pub fn new(len: usize, cold: &[Range<usize>]) -> Self {
        let mut rare = vec![false; len];
        for range in cold {
            rare[range.clone()].fill(true);
        }
        let split = rare.iter().filter(|&&r| !r).count();
        let mut next = [0, split];
        let at = rare
            .iter()
            .map(|&r| {
                let place = &mut next[usize::from(r)];
                *place += 1;
                *place - 1
            })
            .collect();
        Self { at, split }
    }

    pub fn word(&self, old: usize) -> usize {
        self.at[old]
    }

    /// Reorder `words`, with `gap` more words between both parts in memory.
    /// `data` marks what only looks like an instruction.
    pub fn apply(&self, words: &[u32], data: &[Range<usize>], gap: usize) -> Vec<u32> {
        let place = |i: usize| {
            let at = self.at[i];
            (at + if at < self.split { 0 } else { gap }) as i64
        };
        let mut out = vec![0; words.len()];
        for (i, &w) in words.iter().enumerate() {
            out[self.at[i]] = w;
        }
        let mut code = vec![true; words.len()];
        for range in data {
            code[range.clone()].fill(false);
        }
        for (i, &w) in words.iter().enumerate().filter(|&(i, _)| code[i]) {
            #[cfg(any(test, debug_assertions))]
            if i + 1 < words.len() && place(i + 1) != place(i) + 1 {
                assert!(ends(w), "{w:08x} falls into the other part");
            }
            if let Some(d) = distance(w) {
                let to = (i as i64 + d) as usize;
                out[self.at[i]] = aim(w, place(to) - place(i));
            }
        }
        out
    }
}

#[cfg(test)]
#[test]
fn relative_words_keep_their_targets_and_data_stays() {
    // 0..2 and 9..12 are cold.
    let words = [
        0x1400_0002, // 0: b 2
        0x17ff_ffff, // 1: b 0
        0x5400_0060, // 2: b.eq 5
        0xb4ff_ffc1, // 3: cbz x1,1
        0x3700_00a2, // 4: tbnz w2,#0,9
        0x1000_00a3, // 5: adr x3,10
        0x5800_00a0, // 6: ldr x0,11
        0x97ff_fffb, // 7: bl 2
        0xd65f_03c0, // 8: ret
        0x35ff_ff21, // 9: cbnz w1,2
        0x17ff_fff6, // 10: b 0
        0x1400_0001, // 11: data
    ];
    let data = [Range { start: 11, end: 12 }];
    let targets = [2, 0, 5, 1, 9, 10, 11, 2, usize::MAX, 2, 0];
    let plan = Layout::new(words.len(), &[0..2, 9..12]);
    assert_eq!(plan.split, 7);
    assert_eq!(
        [2, 8, 0, 1, 9, 11].map(|i| plan.word(i)),
        [0, 6, 7, 8, 9, 11]
    );
    for gap in [0, 1, 4000] {
        let out = plan.apply(&words, &data, gap);
        assert_eq!(out[plan.word(11)], words[11]);
        let place = |i: usize| (plan.word(i) + if (2..9).contains(&i) { 0 } else { gap }) as i64;
        for (i, &to) in targets.iter().enumerate() {
            let w = out[plan.word(i)];
            assert_eq!(
                distance(w).map(|d| place(i) + d),
                distance(words[i]).map(|_| place(to))
            );
            // Only the distance changes.
            if distance(w).is_some() {
                assert_eq!(aim(w, 0), aim(words[i], 0));
            }
        }
    }
}
