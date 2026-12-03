// The Rust shape of a byte range on the wire: a path, an inclusive start and
// an exclusive end. Named once so every ranged type spells it the same way.

export const BYTE_RANGE_FIELD_OVERRIDES = { path: "PathBuf", start_byte: "usize", end_byte: "usize" };
