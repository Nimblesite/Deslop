//! Bounds-checked reads off a cache blob's cursor
//! ([PIPELINE-INCREMENTAL-INTEGRITY]).

use std::io::{self, Cursor};

use super::invalid_data;

/// Reads exactly `N` bytes out of the cursor.
fn read_array<const N: usize>(cursor: &mut Cursor<&[u8]>) -> io::Result<[u8; N]> {
    read_slice(cursor, N)?
        .try_into()
        .map_err(|_| invalid_data("cache record has the wrong fixed width"))
}

/// Borrows exactly `len` bytes from the cursor and advances it once.
pub(super) fn read_slice<'a>(cursor: &mut Cursor<&'a [u8]>, len: usize) -> io::Result<&'a [u8]> {
    let start = usize::try_from(cursor.position())
        .map_err(|_| invalid_data("cache cursor position exceeds this platform"))?;
    let end = start
        .checked_add(len)
        .ok_or_else(|| invalid_data("cache record length overflows"))?;
    let bytes = (*cursor.get_ref())
        .get(start..end)
        .ok_or_else(|| invalid_data("cache record exceeds the bytes remaining"))?;
    let position = u64::try_from(end)
        .map_err(|_| invalid_data("cache cursor position exceeds the blob format"))?;
    cursor.set_position(position);
    Ok(bytes)
}

/// Reads a little-endian `u32` out of the cursor.
pub(super) fn read_u32(cursor: &mut Cursor<&[u8]>) -> io::Result<u32> {
    Ok(u32::from_le_bytes(read_array(cursor)?))
}

/// Reads a little-endian `u64` out of the cursor.
pub(in crate::fpcache) fn read_u64(cursor: &mut Cursor<&[u8]>) -> io::Result<u64> {
    Ok(u64::from_le_bytes(read_array(cursor)?))
}
