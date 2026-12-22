// Shared wire-type metadata helpers for typeDiagram code generation.
// Named once so every ranged type, serde derive set, and optional field spells it identically.

export const BYTE_RANGE_FIELD_OVERRIDES = { path: "PathBuf", start_byte: "usize", end_byte: "usize" };
export const DERIVES_SERDE = ["Debug", "Clone", "Serialize", "Deserialize"];
export const DERIVES_COPY_SERDE = ["Debug", "Clone", "Copy", "Serialize", "Deserialize"];
export const DERIVES_ENUM_HASH = ["Debug", "Clone", "Copy", "PartialEq", "Eq", "Hash", "Serialize", "Deserialize"];
export const OPTIONAL_SERDE_ATTRS = ["default", 'skip_serializing_if = "Option::is_none"'];

/** Declares a snake_case serde enum with shared derive list and variant docs. */
export const snakeEnum = (docs, variantDocs, derives = DERIVES_ENUM_HASH) => ({
  docs,
  derives,
  serdeAttrs: ['rename_all = "snake_case"'],
  variantDocs,
});

/** Declares an optional field that defaults on deserialize and omits `None` on wire. */
export const optionalWireField = (field) => ({
  fieldSerdeAttrs: { [field]: OPTIONAL_SERDE_ATTRS },
  tsOptional: [field],
});

/** Declares a byte-ranged struct with `BYTE_RANGE_FIELD_OVERRIDES` and `DERIVES_SERDE`. */
export const byteRangeType = (docs, fieldDocs) => ({
  docs,
  derives: DERIVES_SERDE,
  fieldOverrides: BYTE_RANGE_FIELD_OVERRIDES,
  fieldDocs,
});
