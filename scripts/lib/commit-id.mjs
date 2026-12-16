// [CORPUS-PIN] A pinned corpus commit must be a full 40-character lowercase hex SHA.

export const COMMIT_ID_LENGTH = 40;
const COMMIT_ID_ALPHABET = "0123456789abcdef";

/**
 * True when `value` is a full 40-character lowercase git object name.
 *
 * @param {unknown} value
 * @returns {boolean}
 */
export function isCommitId(value) {
  return (
    typeof value === "string" &&
    value.length === COMMIT_ID_LENGTH &&
    [...value].every((character) => COMMIT_ID_ALPHABET.includes(character))
  );
}
