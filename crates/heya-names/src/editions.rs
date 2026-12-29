//! Edition spellings. Release tags have a fixed priority. Library labels follow
//! the order in the file name and can include a numbered anniversary.
use crate::pattern;
use regex::Regex;
use std::sync::LazyLock;

struct Rule {
    label: &'static str,
    release: &'static str,
    library: &'static str,
}

const fn rule(label: &'static str, release: &'static str, library: &'static str) -> Rule {
    Rule {
        label,
        release,
        library,
    }
}

const fn both(label: &'static str, words: &'static str) -> Rule {
    rule(label, words, words)
}

// Empty patterns exclude the spelling from that reader.
const RULES: &[Rule] = &[
    rule(
        "Director's Cut",
        "director'?s? (?:cut|edition)|dc",
        "director[’']?s? (?:cut|edition)",
    ),
    rule(
        "Extended",
        "extended",
        "extended(?: (?:cut|edition|version))?",
    ),
    rule(
        "Theatrical",
        "theatrical",
        "theatrical(?: (?:cut|edition|version|release))?",
    ),
    rule("Unrated", "unrated", "unrated(?: (?:cut|edition))?"),
    both("Uncut", "uncut"),
    both("Uncensored", "uncensored"),
    rule("Remastered", "remastered|4k remaster(?:ed)?", "remastered"),
    both("Restored", "restored"),
    rule("IMAX", "imax", "imax(?: (?:enhanced|edition))?"),
    both("Final Cut", "final cut"),
    rule(
        "Ultimate Edition",
        "ultimate (?:cut|edition)",
        "ultimate edition",
    ),
    rule("Ultimate Cut", "", "ultimate cut"),
    both("Special Edition", "special edition"),
    rule(
        "Collector's Edition",
        "collector'?s edition",
        "collector[’']?s edition",
    ),
    rule(
        "Anniversary Edition",
        r"(?:\d{2,3}th )?anniversary(?: edition)?",
        r"(?:[0-9]{1,3}(?:st|nd|rd|th) )?anniversary(?: edition)?",
    ),
    rule("Redux", "", "redux"),
    rule("Despecialized", "", "despecialized"),
    both("Open Matte", "open matte"),
    rule("Fan Edit", "", "fan ?edit"),
    rule(
        "Criterion",
        "criterion",
        "criterion(?: (?:collection|edition))?",
    ),
    rule("Hybrid", "hybrid", ""),
];

pub(super) fn releases() -> impl Iterator<Item = (&'static str, &'static str)> {
    RULES
        .iter()
        .filter(|r| !r.release.is_empty())
        .map(|r| (r.label, r.release))
}

pub(super) fn library(tail: &str) -> Option<String> {
    // One capture per rule, with no captures inside a rule.
    static WORDS: LazyLock<(Regex, Vec<&str>)> = LazyLock::new(|| {
        let (patterns, labels): (Vec<_>, Vec<_>) = RULES
            .iter()
            .filter(|r| !r.library.is_empty())
            .map(|r| (format!("({})", r.library), r.label))
            .unzip();
        let words = pattern(&format!(r"(?i)\b(?:{})\b", patterns.join("|")));
        assert_eq!(words.captures_len(), labels.len() + 1);
        (words, labels)
    });
    let (words, labels) = &*WORDS;
    let mut names = Vec::new();
    for found in words.captures_iter(&tail.replace(['.', '_'], " ")) {
        let index = found.iter().skip(1).position(|m| m.is_some())?;
        let mut name = labels[index].to_owned();
        if found[0].as_bytes()[0].is_ascii_digit() {
            let number = found[0].split_once(' ')?.0.to_ascii_lowercase();
            name = format!("{number} {name}");
        }
        if !names.contains(&name) {
            names.push(name);
        }
    }
    (!names.is_empty()).then(|| names.join(", "))
}

#[cfg(test)]
mod tests {
    use crate::{Kind, library::edition, read};
    use std::path::Path;

    #[test]
    fn files_keep_descriptive_cuts_and_releases_accept_short_tags() {
        let file = "Quiet.Quay.2018.Ultimate.Cut.DC.21st.Anniversary.Edition.mkv";
        assert_eq!(
            edition(Path::new(file)).unwrap(),
            "Ultimate Cut, 21st Anniversary Edition"
        );
        assert_eq!(
            read(file, Kind::Film).editions,
            ["Director's Cut", "Ultimate Edition", "Anniversary Edition"]
        );
        assert_eq!(edition(Path::new("Extended Tide (2018).mkv")), None);
    }
}
