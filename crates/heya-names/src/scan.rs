//! Tokens common to release names and library paths. The caller chooses which
//! matches count as evidence for its input.
use crate::pattern;
use regex::{Match, Regex};
use std::sync::LazyLock;

/// The readers normalize characters differently before comparing letters and digits.
pub(super) fn title_key(chars: impl Iterator<Item = char>) -> String {
    chars
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Four digits ending at a word boundary. Keep byte offsets into the original
/// text so each reader can check its own delimiters without copying the title.
pub(super) fn years(text: &str) -> impl Iterator<Item = Match<'_>> {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?:18|19|20)\d{2}\b"));
    YEAR.find_iter(text)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NumberList {
    Release,
    Library,
}

impl NumberList {
    /// Both readers have already isolated the number list. A library token has
    /// at most four digits per number. Release packs also allow spaces and `~`.
    pub(super) fn expand(self, text: &str) -> Option<Vec<u16>> {
        static NUMBER: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)([-~]?)[ ex]*(\d+)"));
        let mut all = Vec::new();
        for found in NUMBER.captures_iter(text) {
            let Ok(number) = found[2].parse::<u16>() else {
                if self == Self::Library {
                    return None;
                }
                continue;
            };
            if !found[1].is_empty()
                && let Some(&last) = all.last()
            {
                let span = number.checked_sub(last)?;
                // A library file has a stricter range limit than a release pack.
                let valid = match self {
                    Self::Library => (1..=100).contains(&span),
                    Self::Release => span < 400,
                };
                if !valid {
                    return None;
                }
                if span > 0 {
                    all.extend(last + 1..=number);
                }
            } else if !all.contains(&number) {
                all.push(number);
            }
        }
        (!all.is_empty()).then_some(all)
    }
}

#[cfg(test)]
mod tests {
    use super::NumberList::{Library, Release};
    use crate::{fold, library::equal_title};

    #[test]
    fn library_titles_keep_accents_that_release_names_can_omit() {
        let title = "Amélie & Søn: Part 2";
        let plain = "Amelie and søn part 2";
        assert_eq!(fold(title), fold(plain));
        assert!(!equal_title(title, plain));
        assert!(equal_title(title, "amélie and søn part 2"));
        assert_eq!(fold("A×B"), fold("AxB"));
        assert!(!equal_title("A×B", "AxB"));
    }

    #[test]
    fn files_and_packs_share_ranges_but_have_different_limits() {
        for reader in [Library, Release] {
            assert_eq!(reader.expand("03E04-E06"), Some(vec![3, 4, 5, 6]));
            assert_eq!(reader.expand("03-01"), None);
        }
        assert_eq!(Library.expand("1-102"), None);
        assert_eq!(Release.expand("1-102").unwrap().len(), 102);
        assert_eq!(Release.expand("1-401"), None);
        assert_eq!(Library.expand("3-3"), None);
        assert_eq!(Release.expand("3-3"), Some(vec![3]));
    }
}
