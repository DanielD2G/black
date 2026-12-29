//! Functions that Black brings along as code of the program, see src/win/guest.
//! One that calls back all the time runs like the rest of the program there,
//! instead of coming to the dispatcher for each call.
use super::*;

const SORT: &[u8] = include_bytes!("../guest/sort.bin");

fn sorts(import: &str) -> bool {
    matches!(
        import,
        "api-ms-win-crt-utility-l1-1-0.dll!qsort" | "msvcrt.dll!qsort"
    )
}

impl System {
    /// Where the program finds qsort.
    pub(crate) fn guest_sort(&mut self, image: &mut Image) -> Result<u64> {
        if self.libraries.sort == 0 {
            let at = self.virtual_alloc(image, 0, SORT.len() as u64, 0x3000, 0x20)?;
            if at == 0 {
                return Err("no memory for qsort".into());
            }
            let p = image.offset(at, SORT.len())?;
            image.mem[p..p + SORT.len()].copy_from_slice(SORT);
            self.libraries.sort = at;
        }
        Ok(self.libraries.sort)
    }

    /// Binds the imports from `first` on that are here and in no library of the
    /// program, so that a call goes straight to them.
    pub(crate) fn bind_guest_code(&mut self, image: &mut Image, first: usize) -> Result<()> {
        // The code here is for a 64-bit program.
        if crate::wow::enabled() {
            return Ok(());
        }
        if first == 0 {
            self.install_seh(image)?;
        }
        let found: Vec<_> = image
            .imports
            .values()
            .enumerate()
            .skip(first)
            .filter_map(|(index, import)| {
                if sorts(import) {
                    return Some((index, None));
                }
                let offset = time::variable(import.strip_prefix("msvcrt.dll!")?)?;
                Some((index, Some(offset)))
            })
            .filter(|&(index, _)| self.libraries.redirects.get(index).is_none_or(|&t| t == 0))
            .collect();
        for (index, offset) in found {
            let target = match offset {
                Some(offset) => self.zone_variable(image, offset)?,
                None => self.guest_sort(image)?,
            };
            forward::bind_slot(
                &mut image.mem,
                &image.iat,
                &mut self.libraries.redirects,
                index,
                target,
            )?;
        }
        Ok(())
    }
}
