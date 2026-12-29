//! The structures that Steam passes to a program and that Windows lays out in
//! another way than the native client. `tools/wow-steam` makes the table.
use std::sync::LazyLock;

const TEXT: &str = include_str!("layouts.txt");

pub(crate) struct Layout {
    pub native: usize,
    pub windows: usize,
    /// The native offset, the Windows offset and the length of what moves.
    pieces: Vec<[usize; 3]>,
}

impl Layout {
    fn new(mut words: std::str::SplitWhitespace) -> Option<Self> {
        let native = words.next()?.parse().ok()?;
        let windows = words.next()?.parse().ok()?;
        let pieces = words
            .map(|piece| {
                let mut numbers = piece.split(':').map(|n| n.parse().ok());
                Some([numbers.next()??, numbers.next()??, numbers.next()??])
            })
            .collect::<Option<_>>()?;
        Some(Self {
            native,
            windows,
            pieces,
        })
    }

    pub fn to_windows(&self, from: &[u8], to: &mut [u8]) {
        for &[native, windows, size] in &self.pieces {
            to[windows..windows + size].copy_from_slice(&from[native..native + size]);
        }
    }

    #[cfg_attr(not(black_steam), allow(dead_code))]
    pub fn to_native(&self, from: &[u8], to: &mut [u8]) {
        for &[native, windows, size] in &self.pieces {
            to[native..native + size].copy_from_slice(&from[windows..windows + size]);
        }
    }
}

struct Table {
    structures: Vec<(u8, Layout)>,
    callbacks: Vec<(i32, Layout)>,
}

static TABLE: LazyLock<Table> = LazyLock::new(|| {
    let mut table = Table {
        structures: Vec::new(),
        callbacks: Vec::new(),
    };
    for line in TEXT.lines() {
        let mut words = line.split_whitespace();
        match (words.next(), words.next()) {
            (Some("S"), Some(letter)) => {
                let layout = words.next().and_then(|_| Layout::new(words));
                let layout = layout.expect("a Steam structure");
                table.structures.push((letter.as_bytes()[0], layout));
            }
            (Some("C"), Some(number)) => {
                let number = number.parse().expect("a Steam callback");
                let layout = Layout::new(words).expect("a Steam callback");
                table.callbacks.push((number, layout));
            }
            _ => {}
        }
    }
    table
});

/// The structure behind a letter of the table of methods.
#[cfg_attr(not(black_steam), allow(dead_code))]
pub(crate) fn structure(letter: u8) -> Option<&'static Layout> {
    let found = TABLE.structures.iter().find(|(l, _)| *l == letter);
    found.map(|(_, layout)| layout)
}

/// The data of a callback, by the size that one of the two sides gives it.
/// Without an entry both sides have the same bytes.
pub(crate) fn callback(kind: i32, matches: impl Fn(&Layout) -> bool) -> Option<&'static Layout> {
    let mut found = TABLE.callbacks.iter().filter(|(k, _)| *k == kind);
    found
        .find(|(_, layout)| matches(layout))
        .map(|(_, layout)| layout)
}

/// The data of a callback as Windows expects it.
pub(crate) fn windows_callback(kind: i32, data: Vec<u8>) -> Vec<u8> {
    let Some(layout) = callback(kind, |l| l.native == data.len()) else {
        return data;
    };
    let mut out = vec![0; layout.windows];
    layout.to_windows(&data, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_callbacks_gain_the_windows_padding() {
        let bytes = |n: u8| (1..=n).collect::<Vec<u8>>();
        let stats = windows_callback(1101, bytes(20));
        assert_eq!(
            (stats.len(), &stats[..20], &stats[20..]),
            (24, &bytes(20)[..], &[0; 4][..])
        );
        let lobby = windows_callback(513, bytes(12));
        assert_eq!(lobby, [1, 2, 3, 4, 0, 0, 0, 0, 5, 6, 7, 8, 9, 10, 11, 12]);
        for (kind, native, windows) in [
            (152, 16, 24),
            (304, 12, 16),
            (504, 20, 24),
            (505, 20, 24),
            (506, 28, 32),
            (1102, 12, 16),
            (1103, 148, 152),
            (1104, 12, 16),
            (1105, 20, 24),
            (1106, 28, 32),
            (1112, 12, 16),
            (1307, 272, 280),
        ] {
            let data = windows_callback(kind, vec![0; native]);
            assert_eq!(data.len(), windows, "{kind}");
        }
        // A size that Steam did not document, or an unlisted kind, stays as is.
        assert_eq!(windows_callback(1101, bytes(24)), bytes(24));
        assert_eq!(windows_callback(331, bytes(12)), bytes(12));
    }

    #[test]
    fn a_structure_inside_of_a_callback_changes_as_it_does_alone() {
        // SteamUGCRequestUGCDetailsResult_t has the details of an item and then a flag.
        for (letter, flag) in [
            (b'D', [9760, 9768]),
            (b'E', [9764, 9776]),
            (b'F', [9772, 9784]),
        ] {
            let details = structure(letter).unwrap();
            let mut native: Vec<u8> = (0..details.native).map(|i| (i % 251) as u8).collect();
            let mut alone = vec![0; details.windows];
            details.to_windows(&native, &mut alone);
            native.resize(native.len() + 4, 0);
            native[flag[0]] = 1;
            let data = windows_callback(3402, native);
            assert_eq!(data[..flag[1]], alone[..flag[1]]);
            assert_eq!(data[flag[1]], 1);
        }
    }

    #[test]
    fn a_structure_survives_the_way_there_and_back() {
        let details = structure(b'E').unwrap();
        assert_eq!((details.native, details.windows), (9764, 9776));
        let native: Vec<u8> = (0..details.native).map(|i| i as u8).collect();
        let mut windows = vec![0; details.windows];
        details.to_windows(&native, &mut windows);
        // The owner of the item follows the odd size of its description.
        assert_eq!(windows[8160..8168], native[8156..8164]);
        let mut back = vec![0; details.native];
        details.to_native(&windows, &mut back);
        assert_eq!(back[..8153], native[..8153]);
        assert_eq!(back[8156..], native[8156..]);
        assert!(structure(b'Z').is_none());
    }
}
