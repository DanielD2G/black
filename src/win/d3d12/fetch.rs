//! Other cores have just written the commands of a list and the descriptors that
//! they name. Reading them one after another would wait for each. The queue asks
//! for those of the next commands instead, while it works on one.
use super::*;
use crate::trial;

/// Brings a cache line closer. The address may be anything.
#[inline]
pub(super) fn line<T>(at: *const T) {
    #[cfg(target_arch = "aarch64")]
    unsafe {
        std::arch::asm!("prfm pldl1keep, [{}]", in(reg) at, options(nostack, preserves_flags, readonly));
    }
    #[cfg(not(target_arch = "aarch64"))]
    let _ = at;
}

#[inline]
pub(super) fn lines<T>(at: *const T, count: usize) {
    for offset in (0..count * size_of::<T>()).step_by(64) {
        line(at.wrapping_byte_add(offset));
    }
}

impl Command {
    fn tables(&self) -> Option<&Arc<roots::Tables>> {
        match self {
            Command::Dispatch(dispatch) => Some(dispatch.tables()),
            Command::Draw(call)
            | Command::Surface(surfaces::Operation {
                action: surfaces::Action::Draw(call),
                ..
            }) => call.tables(),
            _ => None,
        }
    }
}

/// Each step reads what an earlier one has asked for.
#[inline]
pub(super) fn ahead(commands: &[Command], at: usize, image: &dyn Guest) {
    if !trial::on(trial::FETCH) {
        return;
    }
    let tables = |distance: usize| commands.get(at + distance).and_then(Command::tables);
    if let Some(tables) = tables(3) {
        lines(Arc::as_ptr(tables), 1);
    }
    if let Some(tables) = tables(2) {
        tables.fetch_data();
    }
    if let Some(tables) = tables(1) {
        tables.fetch_places(image);
    }
}
