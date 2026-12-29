//! Steamworks packs callback structures to 4 bytes on Linux and to 8 on Windows.
use crate::wow::layouts;

/// Insert the padding that MSVC adds before a 64-bit field or at the end of a structure
/// that has one. Unknown kinds keep their bytes, and the guest's own size check still
/// rejects a layout that the table misses.
pub(crate) fn windows(kind: i32, mut data: Vec<u8>) -> Vec<u8> {
    if kind == 703 && data.len() >= 16 {
        // SteamAPICallCompleted_t announces the size that the guest will ask for.
        let field = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap());
        let (result, size) = (field(8) as i32, field(12) as usize);
        if let Some(layout) = layouts::callback(result, |l| l.native == size) {
            data[12..16].copy_from_slice(&(layout.windows as u32).to_le_bytes());
        }
        return data;
    }
    layouts::windows_callback(kind, data)
}

/// The size to request from Steam for a result that the guest reads as `size` bytes.
#[cfg(any(black_steam, test))]
pub(crate) fn native_size(kind: i32, size: usize) -> usize {
    layouts::callback(kind, |l| l.windows == size).map_or(size, |l| l.native)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_steam_structures_gain_the_windows_padding() {
        let bytes = |n: u8| (1..=n).collect::<Vec<u8>>();
        let stats = windows(1101, bytes(20));
        assert_eq!(
            (stats.len(), &stats[..20], &stats[20..]),
            (24, &bytes(20)[..], &[0; 4][..])
        );
        for kind in [513, 1111] {
            let data = windows(kind, bytes(12));
            assert_eq!(data, [1, 2, 3, 4, 0, 0, 0, 0, 5, 6, 7, 8, 9, 10, 11, 12]);
        }
        for (kind, native, size) in [
            (152, 16, 24),
            (1102, 12, 16),
            (1103, 148, 152),
            (1106, 28, 32),
            (1110, 12, 16),
            (1307, 272, 280),
        ] {
            assert_eq!(windows(kind, vec![0; native]).len(), size);
            assert_eq!(native_size(kind, size), native);
            assert_eq!(native_size(kind, native), native);
        }
        // A size that Steam did not document, or an unlisted kind, stays as is.
        assert_eq!(windows(1101, bytes(24)), bytes(24));
        assert_eq!(windows(331, bytes(12)), bytes(12));
        assert_eq!(native_size(331, 12), 12);
    }

    #[test]
    fn completed_calls_announce_the_windows_size() {
        let event = |kind: u32, size: u32| {
            let mut data = 9u64.to_le_bytes().to_vec();
            data.extend(kind.to_le_bytes());
            data.extend(size.to_le_bytes());
            data
        };
        assert_eq!(windows(703, event(1101, 20)), event(1101, 24));
        assert_eq!(windows(703, event(1101, 24)), event(1101, 24));
        assert_eq!(windows(703, event(168, 8)), event(168, 8));
    }
}
