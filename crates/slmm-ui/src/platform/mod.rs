//! Платформенная часть терминала. Оба модуля отдают одинаковый набор:
//! `Restore`, `enter`, `leave`, `size`, `write_cells`, `read_input`, `HAS_CELLS`.

#[cfg(windows)]
#[allow(unsafe_code)]
mod win32;
#[cfg(windows)]
pub(crate) use win32::*;

#[cfg(not(windows))]
mod unix;
#[cfg(not(windows))]
pub(crate) use unix::*;
