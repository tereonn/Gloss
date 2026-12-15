//! Which keyboard layouts the keys of commands come in.
//!
//! Hides that a command means the same on the Russian layout (ЙЦУКЕН) as on the Latin one: a
//! character typed on the Russian layout is read as the Latin one of the same key. Text being
//! written is not read through it.

/// Is the Russian characters and the Latin ones of the same keys, in the same order. On the
/// Russian layout the key of `?` gives `,` with `Shift`.
const KEYS: [(&str, &str); 2] = [
    ("йцукенгшщзфывапролдячсмить,", "qwertyuiopasdfghjklzxcvbnm?"),
    ("ЙЦУКЕНГШЩЗФЫВАПРОЛДЯЧСМИТЬ", "QWERTYUIOPASDFGHJKLZXCVBNM"),
];

/// Returns the Latin character of the key `c` is typed with on the Russian layout; any other
/// character as it is.
pub fn latin(c: char) -> char {
    KEYS.iter()
        .find_map(|(russian, latin)| {
            let index = russian.chars().position(|r| r == c)?;
            latin.chars().nth(index)
        })
        .unwrap_or(c)
}
