//! Tokens common to release names and library paths. The caller chooses which
//! matches count as evidence for its input.
use crate::pattern;
use regex::{Match, Regex};
use std::sync::LazyLock;

/// Four digits ending at a word boundary. Keep byte offsets into the original
/// text so each reader can check its own delimiters without copying the title.
pub(super) fn years(text: &str) -> impl Iterator<Item = Match<'_>> {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?:18|19|20)\d{2}\b"));
    YEAR.find_iter(text)
}
