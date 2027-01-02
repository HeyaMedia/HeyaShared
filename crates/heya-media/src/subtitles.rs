//! What the name of a subtitle file says, and to which video it belongs.

/// The endings of subtitle files.
pub const ENDINGS: [&str; 9] = [
    "srt", "ass", "ssa", "vtt", "sub", "idx", "sup", "smi", "ttml",
];

/// Two letters, and the words that name this language in a file name.
const LANGUAGES: [(&str, &[&str]); 38] = [
    ("en", &["eng", "english"]),
    ("da", &["dan", "danish", "dansk"]),
    ("de", &["ger", "deu", "german", "deutsch"]),
    ("fr", &["fre", "fra", "french"]),
    ("es", &["spa", "spanish", "castellano"]),
    ("it", &["ita", "italian"]),
    ("pt", &["por", "portuguese"]),
    ("nl", &["dut", "nld", "dutch", "flemish"]),
    ("sv", &["swe", "swedish", "svenska"]),
    ("no", &["nor", "norwegian", "norsk"]),
    ("nb", &["nob"]),
    ("nn", &["nno"]),
    ("fi", &["fin", "finnish", "suomi"]),
    ("is", &["ice", "isl", "icelandic"]),
    ("pl", &["pol", "polish"]),
    ("cs", &["cze", "ces", "czech"]),
    ("sk", &["slo", "slk", "slovak"]),
    ("hu", &["hun", "hungarian"]),
    ("ro", &["rum", "ron", "romanian"]),
    ("bg", &["bul", "bulgarian"]),
    ("el", &["gre", "ell", "greek"]),
    ("tr", &["tur", "turkish"]),
    ("ru", &["rus", "russian"]),
    ("uk", &["ukr", "ukrainian"]),
    ("he", &["heb", "hebrew"]),
    ("ar", &["ara", "arabic"]),
    ("fa", &["per", "fas", "persian"]),
    ("hi", &["hin", "hindi"]),
    ("ta", &["tam", "tamil"]),
    ("te", &["tel", "telugu"]),
    ("ml", &["mal", "malayalam"]),
    ("kn", &["kan", "kannada"]),
    ("bn", &["ben", "bengali"]),
    ("ja", &["jpn", "jap", "japanese"]),
    ("ko", &["kor", "korean"]),
    ("zh", &["chi", "zho", "chinese"]),
    ("th", &["tha", "thai"]),
    ("vi", &["vie", "vietnamese"]),
];

/// Words that say what kind of subtitles they are.
const KINDS: [&str; 7] = [
    "forced",
    "default",
    "sdh",
    "cc",
    "full",
    "subs",
    "subtitles",
];

fn words(text: &str) -> impl DoubleEndedIterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
}

fn code(word: &str) -> Option<&'static str> {
    LANGUAGES
        .iter()
        .find(|(code, names)| *code == word || names.contains(&word))
        .map(|(code, _)| *code)
}

/// The two letters of the language that a name ends with, such as `2_English`
/// or `Ferry.2021.eng`.
pub fn language(name: &str) -> Option<&'static str> {
    let last: Vec<String> = words(name).rev().take(3).collect();
    let mut found = last.iter().filter_map(|word| code(word));
    match found.next() {
        // `en.hi`: for people who hear badly, and not Hindi.
        Some("hi") if last.iter().any(|w| w == "hi") => Some(found.next().unwrap_or("hi")),
        found => found,
    }
}

/// Whether the words of a name say this, such as `forced`.
pub fn says(name: &str, what: &str) -> bool {
    words(name).any(|word| word == what)
}

/// Whether a folder holds only the subtitles of the folder above it.
pub fn folder(name: &str) -> bool {
    ["subs", "subtitles", "sub"]
        .iter()
        .any(|n| name.eq_ignore_ascii_case(n))
}

/// What stands behind the name of the video in that of its subtitle, such as
/// `.en.forced.srt`. `alone` when no other video is there: then every subtitle
/// belongs to this one, and its name is made from what it says. `None` when it
/// belongs to another video, or is no subtitle.
pub fn tail(subtitle: &str, video: &str, alone: bool) -> Option<String> {
    let (own, ending) = subtitle.rsplit_once('.')?;
    let ending = ending.to_lowercase();
    if !ENDINGS.contains(&ending.as_str()) {
        return None;
    }
    let stem = video.rsplit_once('.').map_or(video, |(stem, _)| stem);
    if let Some(rest) = subtitle.strip_prefix(stem).filter(|r| r.starts_with('.')) {
        return Some(rest.to_owned());
    }
    if !alone {
        return None;
    }
    let mut out = language(own).map_or(String::new(), |code| format!(".{code}"));
    if says(own, "forced") {
        out += ".forced";
    }
    if says(own, "sdh") || says(own, "cc") {
        out += ".sdh";
    }
    Some(format!("{out}.{ending}"))
}

/// `s01e02`, `1x02`, or a year: what tells two videos of one title apart.
fn sets_apart(word: &str) -> bool {
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let pair = |text: &str, by: char| {
        text.split_once(by)
            .is_some_and(|(a, b)| digits(a) && b.starts_with(|c: char| c.is_ascii_digit()))
    };
    word.strip_prefix('s').is_some_and(|rest| pair(rest, 'e'))
        || pair(word, 'x')
        || word.len() == 4 && digits(word) && (word.starts_with("19") || word.starts_with("20"))
}

/// Whether the episode and the year in the name of a subtitle, if it has any,
/// stand in that of the video or of its folder too.
pub(crate) fn same_episode(subtitle: &str, video: &str, folder: &str) -> bool {
    let known: Vec<String> = words(video).chain(words(folder)).collect();
    words(subtitle).all(|word| !sets_apart(&word) || known.contains(&word))
}

/// Whether a subtitle with a name of its own can belong to the only video of
/// a folder. It names nothing but a language, or it begins like the video.
pub(crate) fn same_title(subtitle: &str, video: &str, folder: &str) -> bool {
    let known: Vec<String> = words(video).chain(words(folder)).collect();
    let small = |w: &String| {
        matches!(w.as_str(), "the" | "a" | "an")
            || KINDS.contains(&w.as_str())
            || code(w).is_some()
            || w.len() < 3 && w.bytes().all(|b| b.is_ascii_digit())
    };
    words(subtitle)
        .find(|w| !small(w))
        .is_none_or(|word| known.contains(&word))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_stands_at_the_end() {
        for (name, code) in [
            ("2_English", Some("en")),
            ("Ferry.2021.eng", Some("en")),
            ("Ferry.Danish", Some("da")),
            (".eng.sdh.0", Some("en")),
            (".en.hi", Some("en")),
            (".hi", Some("hi")),
            (".pt-BR", Some("pt")),
            ("Ferry.2021", None),
            ("", None),
        ] {
            assert_eq!(language(name), code, "{name}");
        }
    }

    #[test]
    fn what_stands_behind_the_name_of_the_video() {
        let of = |name: &str, alone| tail(name, "x.ferry.2021.mkv", alone);
        assert_eq!(of("x.ferry.2021.en.srt", false).as_deref(), Some(".en.srt"));
        assert_eq!(of("2_English.srt", false), None);
        assert_eq!(of("2_English.srt", true).as_deref(), Some(".en.srt"));
        let forced = "Ferry.Danish.Forced.SDH.ASS";
        assert_eq!(of(forced, true).as_deref(), Some(".da.forced.sdh.ass"));
        assert_eq!(of("x.ferry.2021.nfo", true), None);
    }

    #[test]
    fn a_name_of_its_own_must_not_point_elsewhere() {
        let fits = |sub: &str, video: &str, folder: &str| {
            same_episode(sub, video, folder) && same_title(sub, video, folder)
        };
        let folder = "The Ferry (2021)";
        for sub in ["2_Danish", "English.forced", "The.Ferry.2021.720p.eng"] {
            assert!(fits(sub, "ferry-tin", folder), "{sub}");
        }
        for sub in ["The.Tide.eng", "The.Ferry.1987.eng"] {
            assert!(!fits(sub, "The Ferry (2021)", folder), "{sub}");
        }
        assert!(fits(
            "Tide.S01E02.720p.en",
            "Tide - S01E02 - Fog",
            "Season 01"
        ));
        assert!(!fits("Tide.S01E03.en", "Tide - S01E02 - Fog", "Season 01"));
        assert!(!fits("Tide.1x03.en", "Tide - S01E02 - Fog", "Season 01"));
    }
}
