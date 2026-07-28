//! Shared field-access helpers for typed-command body parsers.
//!
//! The row-based commands split a body line into fields two ways:
//! `shlex::split` (for `#{q:}`-quoted output) yields `Vec<String>`, and
//! `str::split('\t')` (for tab-separated output) yields `Vec<&str>`. The
//! [`FieldSlice`] trait lets the optional/bool/numeric accessors below be
//! written once and used by both, so the row commands don't each re-spell the
//! `.get(i).filter(!empty).and_then(parse)` / `.is_some_and(|s| s == "1")`
//! chains.

/// Borrow the i-th field of a split line as `&str`, or `None` if out of range.
/// Implemented for the two containers row parsers produce: `Vec<String>`
/// (shlex) and `Vec<&str>` (tab-split), via a single blanket impl over
/// `AsRef<str>`.
pub(crate) trait FieldSlice {
    fn field(&self, i: usize) -> Option<&str>;
}

impl<T: AsRef<str>> FieldSlice for Vec<T> {
    fn field(&self, i: usize) -> Option<&str> {
        self.get(i).map(|s| s.as_ref())
    }
}

/// Optional parsed field. `None` if the field is absent, empty, or fails to
/// parse. Empty is covered by parse failure (`"".parse::<T>()` errors), so no
/// separate emptiness filter is needed — this matches the row commands'
/// prior inline behavior exactly.
pub(crate) fn opt_parse<F: FieldSlice + ?Sized, T: std::str::FromStr>(
    fields: &F,
    i: usize,
) -> Option<T> {
    fields.field(i).and_then(|s| s.parse().ok())
}

/// Boolean flag field: `true` only when the field is exactly `"1"`. Absent,
/// empty, or any other value yields `false`. Matches tmux's `0`/`1` encoding
/// of boolean format variables.
pub(crate) fn flag<F: FieldSlice + ?Sized>(fields: &F, i: usize) -> bool {
    fields.field(i).is_some_and(|s| s == "1")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opt_parse_handles_empty_absent_and_garbage() {
        let shlex_fields = vec!["5".to_string(), "".to_string(), "x".to_string()];
        assert_eq!(opt_parse::<_, u32>(&shlex_fields, 0), Some(5));
        assert_eq!(opt_parse::<_, u32>(&shlex_fields, 1), None); // empty -> parse fails
        assert_eq!(opt_parse::<_, u32>(&shlex_fields, 2), None); // non-numeric
        assert_eq!(opt_parse::<_, u32>(&shlex_fields, 99), None); // out of range

        let tab_fields: Vec<&str> = vec!["7", ""];
        assert_eq!(opt_parse::<_, u32>(&tab_fields, 0), Some(7));
        assert_eq!(opt_parse::<_, u32>(&tab_fields, 1), None);
    }

    #[test]
    fn flag_only_one_is_true() {
        let fields = vec!["1".to_string(), "0".to_string(), "yes".to_string()];
        assert!(flag(&fields, 0));
        assert!(!flag(&fields, 1));
        assert!(!flag(&fields, 2));
        assert!(!flag(&fields, 9));

        let tab: Vec<&str> = vec!["1", ""];
        assert!(flag(&tab, 0));
        assert!(!flag(&tab, 1));
    }
}
