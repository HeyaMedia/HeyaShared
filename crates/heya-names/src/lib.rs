//! Reads what the name of a release says: title, year, episodes, picture,
//! sound, languages and group. It needs no network, database or file.
//!
//! A name has an anchor: the year of a film, or the number of an episode. The
//! title stands before it. Words that could be part of a title, such as
//! `Proper` or `French`, count only behind it.
mod album;
mod editions;
mod episodes;
pub mod library;
pub mod place;
mod scan;
mod tags;

pub use album::{Album, Medium, album};
pub use tags::{Codec, Language, Source};

use episodes::Found;
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

/// What the name should be about. Whoever asks for a release knows this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Film,
    Series,
    Anime,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Date {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

/// What is less than an episode or a season.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Piece {
    /// `S01E05a`
    HalfEpisode,
    /// `04.5`, which was shown between two episodes.
    Between,
    /// `S02 Part 1`
    PartOfSeason,
    /// Whatever came on the disc beside the episodes.
    Extras,
    /// `S02E00`, `S02 Special`: only its title tells which one it is.
    Special,
}

/// What a name says. What it does not say stays empty.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Release {
    pub title: String,
    /// Other names of the same title that stand in the name.
    pub also: Vec<String>,
    pub year: Option<u16>,
    /// More than one for a release of several seasons.
    pub seasons: Vec<u16>,
    /// Empty for whole seasons.
    pub episodes: Vec<u16>,
    /// Numbers without a season. They count from the start of the series, or
    /// belong to its only season.
    pub absolute: Vec<u16>,
    pub aired: Option<Date>,
    pub piece: Option<Piece>,
    /// The words between the number and the technical ones, which are often the
    /// title of the episode.
    pub about: String,
    pub resolution: Option<u16>,
    pub source: Option<Source>,
    /// The untouched picture of a disc, without a new encoding.
    pub remux: bool,
    /// A copy of the disc itself, with its menus.
    pub whole_disc: bool,
    pub codec: Option<Codec>,
    pub hdr: bool,
    pub dolby_vision: bool,
    pub languages: Vec<Language>,
    /// Several sound tracks, without saying which.
    pub several_languages: bool,
    pub editions: Vec<String>,
    /// 1 for the first try, one more for each repair.
    pub version: u8,
    pub repack: bool,
    pub group: Option<String>,
}

fn pattern(text: &str) -> Regex {
    Regex::new(text).expect("a fixed pattern")
}

/// A title for comparison: letters and digits only, without case and accents.
pub fn fold(title: &str) -> String {
    let text = title.replace('&', " and ").replace('×', "x");
    scan::title_key(text.nfkd().filter(|c| !is_combining_mark(*c)))
}

/// A looser key: also without `and` and the articles, which names often drop.
/// Two titles can share it, so it only counts together with a year or number.
pub fn loose(title: &str) -> String {
    let title = title.replace(['&', '+'], " ");
    let words = title.split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’');
    let small = |w: &&str| !matches!(w.to_lowercase().as_str(), "and" | "the" | "a" | "an");
    fold(&words.filter(small).collect::<String>())
}

/// The name with one kind of separator. Every byte keeps its place, so that a
/// place found here is the same place in the name.
fn flat(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '.' | '_' | '[' | ']' | '(' | ')' | '{' | '}' | ',' | '\t' => ' ',
            _ => c,
        })
        .collect()
}

/// The parts of a posting that can hold the name: the quoted file first, then
/// what stands in front of the counter of parts.
fn posting(name: &str) -> Vec<&str> {
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| pattern(r#""([^"]{8,})""#));
    static COUNTER: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*[\[(]\d{1,4}[/+]\d{1,4}[\])]"));
    let quoted = QUOTED.captures(name).and_then(|q| Some(q.get(1)?.as_str()));
    let counter = COUNTER.find(name);
    let front = counter.map(|c| &name[..c.start()]).filter(|f| f.len() > 8);
    let behind = counter.map(|c| name[c.end()..].trim_start_matches([' ', '-']));
    let behind = behind.filter(|b| quoted.is_none() && b.len() > 20);
    let mut all: Vec<&str> = quoted.into_iter().chain(front).chain(behind).collect();
    // `[Quay] A Pack - [Quay] Title - 03`: the group begins the name anew.
    let again = name.strip_prefix('[').and_then(|rest| {
        let group = &name[..rest.find(']')? + 2];
        let at = name.rfind(group).filter(|at| *at > 0)?;
        (quoted.is_none() && front.is_none()).then(|| &name[at..])
    });
    all.extend(again);
    if all.is_empty() || again.is_some() {
        all.push(name);
    }
    all
}

/// The name itself, without a folder, the ending of a file, the sign of a web
/// site, or the word of somebody who posted it again.
fn bare(name: &str) -> &str {
    static AGAIN: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)(?:[ .]?-[ .]?(?:x-?post|\[?n-?z-?b\]?|postbot|repost|obfuscated|scrambled|as-?requested|buymore)|[.-]sample|\.nzb)$",
        )
    });
    static END: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)\.(?:mkv|mp4|avi|m4v|ts|wmv|nzb|(?:part\d+\.)?rar|(?:vol\d+\+\d+\.)?par2|nfo)$",
        )
    });
    static SITE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?i)^(?:\[\s*www\.[^\]]+\]|www\.[a-z0-9-]+\.[a-z]{2,5})[ ._-]*")
    });
    static CODED: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\s+yenc\b.*$"));
    let mut name = name.trim();
    if let Some(coded) = CODED.find(name) {
        name = &name[..coded.start()];
    }
    if let Some((_, file)) = name.rsplit_once('/')
        && file.len() > 12
    {
        name = file;
    }
    while let Some(again) = AGAIN.find(name) {
        name = &name[..again.start()];
    }
    let name = END.find(name).map_or(name, |end| &name[..end.start()]);
    SITE.find(name).map_or(name, |site| &name[site.end()..])
}

fn tidy(title: &str) -> String {
    let words: Vec<&str> = title.split_whitespace().collect();
    words
        .join(" ")
        .trim_matches([' ', '-', ':', '+', '~'])
        .to_owned()
}

/// The last year before the technical words. A year at the very start is a
/// title, as in `1917 2019`.
fn year(flat: &str, name: &str, before: usize) -> Option<(usize, usize, u16)> {
    let all: Vec<_> = scan::years(flat)
        // Release years run from 1880 through 2049. The original expression
        // accepts Unicode decimal digits after these prefixes.
        .filter(|y| {
            matches!(
                y.as_str().as_bytes(),
                [b'1', b'8', b'8' | b'9', ..] | [b'1', b'9', ..] | [b'2', b'0', b'0'..=b'4', ..]
            )
        })
        .filter(|y| {
            let around = |at: Option<char>| at.is_none_or(|c| c == ' ' || c == '-');
            around(flat[..y.start()].chars().next_back()) && around(flat[y.end()..].chars().next())
        })
        .filter(|y| !flat[..y.start()].trim().is_empty())
        .collect();
    let bracket = |y: &&regex::Match<'_>| {
        name[..y.start()].ends_with(['(', '[']) && name[y.end()..].starts_with([')', ']'])
    };
    let mut front = all.iter().filter(|y| y.start() < before);
    let found = front
        .clone()
        .find(bracket)
        .or(front.next_back())
        .or(all.first())?;
    Some((found.start(), found.end(), found.as_str().parse().ok()?))
}

/// Splits `One Title AKA Another`.
fn titles(text: &str) -> (String, Vec<String>) {
    static ALSO: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\s(?:aka|a k a)\s"));
    let mut all = ALSO.split(text).map(tidy).filter(|t| !t.is_empty());
    (all.next().unwrap_or_default(), all.collect())
}

pub fn read(name: &str, kind: Kind) -> Release {
    let clear = |r: &Release| match kind {
        Kind::Film => r.year.is_some() || r.resolution.is_some(),
        _ => !r.seasons.is_empty() || !r.absolute.is_empty() || r.aired.is_some(),
    };
    let mut parts: Vec<Release> = posting(name).into_iter().map(|p| one(p, kind)).collect();
    let best = parts.iter().position(clear).unwrap_or(0);
    let mut release = parts.swap_remove(best);
    // The file can leave out what the posting says.
    for other in parts {
        if release.resolution.is_none() && release.source.is_none() {
            release.resolution = other.resolution;
            release.source = other.source;
            release.remux |= other.remux;
        }
        release.codec = release.codec.or(other.codec);
        release.group = release.group.or(other.group);
    }
    release
}

/// The languages of a name whose episode is known by now. Those that only stand
/// in the title of the episode say nothing about the sound: `Quay Danish`.
pub fn languages_beside(name: &str, kind: Kind, title: &str) -> Vec<Language> {
    let split = |text: &str| -> Vec<(usize, usize, String)> {
        let mut all = Vec::new();
        let mut start = None;
        for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
            match (c.is_alphanumeric() || c == '\'', start) {
                (true, None) => start = Some(at),
                (false, Some(from)) => {
                    all.push((from, at, fold(&text[from..at])));
                    start = None;
                }
                _ => {}
            }
        }
        all
    };
    let title: Vec<String> = split(title).into_iter().map(|w| w.2).collect();
    let words = split(name);
    let same = |w: &[(usize, usize, String)]| w.iter().map(|w| &w.2).eq(title.iter());
    let place = (!title.is_empty())
        .then(|| words.windows(title.len()).rfind(|w| same(w)))
        .flatten();
    let bare = match place {
        Some(words) => {
            let end = words.last().map_or(0, |w| w.1);
            format!(
                "{}{}",
                &name[..words[0].0],
                name[end..].trim_start_matches('.')
            )
        }
        None => name.to_owned(),
    };
    read(&bare, kind).languages
}

fn one(name: &str, kind: Kind) -> Release {
    static FRONT: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\s*\[([^\]]{1,40})\][ ._]*"));
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\[\d{1,3}(?:v\d)?\]"));
    let name = bare(name);
    let mut release = Release {
        version: 1,
        ..Default::default()
    };
    // Fansub groups stand in front.
    let front = FRONT.captures(name).filter(|_| kind != Kind::Film);
    let mut start = front
        .as_ref()
        .map_or(0, |f| f.get(0).map_or(0, |all| all.end()));
    // A second bracket names the group whose work was used.
    while start > 0
        && let Some(more) = FRONT.find(&name[start..])
        && start + more.end() < name.len()
        // `[Quay][Title][02]`: the title, and not a second group.
        && !NUMBER.is_match(&name[start..])
        && !NUMBER.is_match(&name[start + more.end()..])
    {
        start += more.end();
    }
    let text = &name[start..];
    let flat = flat(text);
    let technical = tags::first(&flat).unwrap_or(flat.len());

    let number = match kind {
        Kind::Film => None,
        _ => episodes::find(&flat, technical, kind == Kind::Anime || front.is_some()),
    };
    let anchor = match &number {
        Some(Found { start, .. }) if *start <= technical => {
            // A year that belongs to the title stands right before the number.
            let year = year(&flat[..*start], text, *start)
                .filter(|(_, end, _)| flat[*end..*start].trim_matches([' ', '-']).is_empty());
            release.year = year.map(|y| y.2);
            year.map_or(*start, |y| y.0)
        }
        _ => match year(&flat, text, technical) {
            Some((at, _, year)) => {
                release.year = Some(year);
                at.min(technical)
            }
            None => technical,
        },
    };
    let behind = number.as_ref().map_or(anchor, |n| n.end);
    if let Some(number) = number {
        release.seasons = number.seasons;
        release.episodes = number.episodes;
        release.absolute = number.absolute;
        release.aired = number.aired;
        release.piece = number.piece;
        // `E04.5` stands between two episodes.
        static BETWEEN: LazyLock<Regex> = LazyLock::new(|| pattern(r"^\.5(?:[ ._\]]|$)"));
        let after = number.end.checked_sub(1).and_then(|at| text.get(at..));
        if after.is_some_and(|a| BETWEEN.is_match(a) && !a.starts_with(".5.1")) {
            release.piece = Some(Piece::Between);
        }
        release.version = number.version.max(1);
    }
    (release.title, release.also) = titles(&flat[..anchor]);
    let from = behind.min(technical);
    // `S05 The Long Way Special` is one episode, and no season.
    static SPECIAL: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)\bspecial\b"));
    if !release.seasons.is_empty()
        && release.episodes.is_empty()
        && SPECIAL.is_match(&flat[from..technical])
    {
        release.piece = Some(Piece::Special);
    }
    release.about = tidy(&flat[from..tags::marks(&flat, from, technical)]);
    let (stop, group) = tags::group(text, &flat, from);
    tags::read(&flat[..stop], text, from, technical, &mut release);
    release.group = match front {
        Some(front) => Some(front[1].trim().to_owned()),
        None => group,
    };
    release
}

#[cfg(test)]
mod tests;
