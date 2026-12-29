//! Reads the name of a music release. Its parts come in any order, and hyphens
//! stand within titles too. So it is not cut into pieces: whoever asks says
//! which artist and album they want, and what remains is judged.
use crate::pattern;
use regex::Regex;
use serde::Serialize;
use std::{ops::Range, sync::LazyLock};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Medium {
    Cd,
    Vinyl,
    Web,
    /// SACD, DVD-Audio and Blu-ray.
    HighDisc,
    Cassette,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Album {
    pub artist: bool,
    pub title: bool,
    pub year: Option<u16>,
    /// `None` if the name does not say.
    pub lossless: Option<bool>,
    /// In kilobits for each second.
    pub rate: Option<u16>,
    pub bits: Option<u8>,
    pub kilohertz: Option<u8>,
    pub medium: Option<Medium>,
    pub discs: Option<u8>,
    /// A discography, or a span of years.
    pub many: bool,
    /// Deluxe, remastered, live and such, in small letters.
    pub notes: Vec<String>,
    pub group: Option<String>,
    /// Other artists that are named beside this one, in small letters.
    pub guests: Vec<String>,
    /// Words that nothing explains. With some of them it can be another album
    /// that only holds the wanted title in its own.
    pub rest: Vec<String>,
}

/// A word in its plain form, and where it stands.
struct Word {
    plain: String,
    at: Range<usize>,
}

fn words(text: &str) -> Vec<Word> {
    let mut all: Vec<Word> = Vec::new();
    let mut open = false;
    for (at, sign) in text.char_indices() {
        let end = at + sign.len_utf8();
        if matches!(sign, '\'' | '’' | '`' | '´') || is_combining_mark(sign) {
            continue;
        }
        if sign == '&' {
            let plain = "and".to_owned();
            all.push(Word { plain, at: at..end });
            open = false;
            continue;
        }
        let plain: String = std::iter::once(sign)
            .nfkd()
            .filter(|c| c.is_alphanumeric())
            .flat_map(char::to_lowercase)
            .collect();
        match all.last_mut() {
            _ if plain.is_empty() => open = false,
            Some(word) if open => {
                word.plain.push_str(&plain);
                word.at.end = end;
            }
            _ => {
                all.push(Word { plain, at: at..end });
                open = true;
            }
        }
    }
    all
}

/// Whether a word stands between two artists.
fn joins(word: &str) -> bool {
    matches!(
        word,
        "and" | "feat" | "ft" | "featuring" | "with" | "vs" | "versus" | "x" | "pres" | "presents"
    )
}

/// The words that name other artists: what stands between artist and title
/// after such as `and`, and what follows a `feat`.
fn guests(
    name: &str,
    all: &[Word],
    artist: &Option<Range<usize>>,
    title: &Option<Range<usize>>,
) -> Vec<bool> {
    let mut out = vec![false; all.len()];
    let between = match (artist, title) {
        (Some(a), Some(t)) if a.end <= t.start => a.end..t.start,
        (Some(a), Some(t)) if t.end <= a.start && a.start > 0 => t.end..a.start,
        _ => 0..0,
    };
    // Names before the artist, as in `Pier and Quay-Title`.
    let front = match (artist, title) {
        (Some(a), Some(t)) if a.end <= t.start => 0..a.start,
        _ => 0..0,
    };
    for part in [between, front] {
        if all[part.clone()].iter().any(|w| joins(&w.plain)) {
            out[part].fill(true);
        }
    }
    let mut open = false;
    for (at, word) in all.iter().enumerate() {
        let before = at.checked_sub(1).map_or(0, |b| all[b].at.end);
        let gap = &name[before..word.at.start];
        // A bracket or a hyphen ends the list of names.
        open &= !gap.contains(['(', ')', '[', ']', '{', '}', '-']);
        out[at] |= open;
        open |= matches!(word.plain.as_str(), "feat" | "ft" | "featuring");
        out[at] |= matches!(word.plain.as_str(), "feat" | "ft" | "featuring");
    }
    out
}

/// Whether a word is all that stands in its brackets, and has a digit: the
/// number that a label gave, as `(QUAY012)`.
fn numbered(name: &str, all: &[Word], at: usize) -> bool {
    let word = &all[at];
    let open = name[..word.at.start].rfind(['(', '[', ')', ']']);
    let close = name[word.at.end..].find(['(', '[', ')', ']']);
    let (Some(open), Some(close)) = (open, close.map(|c| c + word.at.end)) else {
        return false;
    };
    let inside = &name[open + 1..close];
    let right = name[open..].starts_with(['(', '[']) && name[close..].starts_with([')', ']']);
    let digits = inside.bytes().filter(u8::is_ascii_digit).count();
    right && digits > 1 && inside.split_whitespace().count() < 4 && inside.len() < 24
}

fn small(word: &str) -> bool {
    matches!(word, "the" | "and" | "a")
}

/// All places where the words of `wanted` stand together. Joined words count
/// as well, as `AC/DC` and `ACDC`, and small ones may be missing.
fn places(all: &[Word], wanted: &str) -> Vec<Range<usize>> {
    let wanted = words(wanted);
    let keep = wanted.iter().all(|w| small(&w.plain));
    let key = |word: &Word| match keep || !small(&word.plain) {
        true => word.plain.clone(),
        false => String::new(),
    };
    let target: String = wanted.iter().map(key).collect();
    if target.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for from in 0..all.len() {
        if key(&all[from]).is_empty() {
            continue;
        }
        let mut so_far = String::new();
        for (to, word) in all.iter().enumerate().skip(from) {
            so_far.push_str(&key(word));
            if so_far == target {
                found.push(from..to + 1);
                break;
            }
            if !target.starts_with(&so_far) {
                break;
            }
        }
    }
    found
}

fn apart(one: &Range<usize>, other: &Range<usize>) -> bool {
    one.end <= other.start || other.end <= one.start
}

/// The places of artist and title. The longest names win, since a short title
/// can be a part of the artist's name.
fn pair(
    all: &[Word],
    artists: &[&str],
    titles: &[&str],
) -> (Option<Range<usize>>, Option<Range<usize>>) {
    let find = |names: &[&str]| -> Vec<Range<usize>> {
        let mut found: Vec<_> = names.iter().flat_map(|n| places(all, n)).collect();
        found.sort_by_key(|r| (std::cmp::Reverse(r.len()), r.start));
        found
    };
    let (artists, titles) = (find(artists), find(titles));
    let both = artists
        .iter()
        .flat_map(|a| titles.iter().map(move |t| (a, t)));
    let best = both
        .filter(|(a, t)| apart(a, t))
        .max_by_key(|(a, t)| (a.len() + t.len(), std::cmp::Reverse(a.start)));
    if let Some((artist, title)) = best {
        return (Some(artist.clone()), Some(title.clone()));
    }
    // An album called as its artist is often named only once.
    let artist = artists.first().cloned();
    let same = titles.iter().find(|t| artist.as_ref() == Some(*t)).cloned();
    let title = match artist {
        Some(_) => same,
        None => titles.first().cloned(),
    };
    (artist, title)
}

const NOTES: &[&str] = &[
    "deluxe",
    "edition",
    "expanded",
    "extended",
    "remaster",
    "remastered",
    "anniversary",
    "limited",
    "special",
    "bonus",
    "reissue",
    "live",
    "compilation",
    "single",
    "ep",
    "album",
    "soundtrack",
    "ost",
    "mixtape",
    "demo",
    "promo",
    "bootleg",
    "remixes",
    "instrumental",
    "acoustic",
    "version",
    "collectors",
    "super",
    "box",
    "boxset",
    "set",
    "complete",
    "explicit",
    "clean",
    "mono",
    "stereo",
    "japan",
    "japanese",
    "import",
    "original",
    "motion",
    "picture",
    "score",
    "digital",
    "advance",
];

const PLAIN: &[&str] = &[
    "flac", "alac", "ape", "wav", "wavpack", "mp3", "aac", "m4a", "ogg", "opus", "vorbis", "cbr",
    "vbr", "kbps", "kbit", "kb", "khz", "bit", "bits", "24bit", "16bit", "32bit", "hi", "res",
    "hires", "lossless", "cd", "cda", "cdda", "cdr", "cdep", "cds", "cdm", "cdrip", "web",
    "webflac", "vinyl", "lp", "sacd", "dsd", "dvda", "dvd", "bluray", "tape", "cassette", "retail",
    "proper", "repack", "read", "nfo", "readnfo", "internal", "int", "eac", "log", "cue", "scans",
    "covers", "artwork", "nzb", "yenc", "with", "in", "the", "and", "a", "by", "from", "disc",
    "discs", "disk", "va", "various", "artists", "qobuz", "tidal", "deezer", "bandcamp", "itunes",
    "amazon", "xpost", "sp", "cdq", "promocd", "digipak", "bundle", "original", "mix", "sample",
    "rar", "par2", "of", "tar", "maxi", "vls", "320kbps", "256kbps", "192kbps", "128kbps",
    "128kbit", "convert",
];

/// Reads a name for a wanted album. The other names of artist and title are
/// welcome: the name of a release has only one of them.
pub fn album(name: &str, artists: &[&str], titles: &[&str]) -> Album {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:19[2-9]\d|20[0-4]\d)$"));
    static SPAN: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\b(?:19[2-9]\d|20[0-4]\d) ?[-–] ?(?:19[2-9]\d|20[0-4]\d)\b"));
    static SOUND: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)\b(?:(16|20|24|32)[ ._-]?bits?\b|(16|20|24|32)[ ._/-]{1,3}(44|48|88|96|176|192)(?:[ .]?[1-4])?(?:[ ._]?k(?:hz)?)?\b)",
        )
    });
    static HERTZ: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)\b(44|48|88|96|176|192)(?:[. ][1-4])?[ ._]?khz\b"));
    static RATE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)\b(?:mp3|aac|cbr|vbr|ogg|web)?[ ._(\[-]*(96|128|160|192|224|256|320)(?:[ ._]?k(?:bps|bit|b)?)?\b",
        )
    });
    static QUICK: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(?:MP3[ ._-]?)?[Vv]([0-2])\b"));
    static DISCS: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?i)\b(\d{1,2})[ ._-]?(?:x[ ._-]?)?(?:cds?|lps?|discs?|vinyls?)\b")
    });
    static MANY: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)\b(?:discography|diskographie|discografia|complete works|anthology collection)\b",
        )
    });
    static GROUP: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"-([A-Za-z0-9_]{2,20}?)(?i:[-_. ]+(?:xpost|int)|[ ]?\[[0-9a-f]{6,12}\])*$")
    });

    let name = crate::bare(crate::posting(name)[0]);
    // Underscores stand for spaces, and take as many bytes.
    let name = &name.replace('_', " ");
    let all = words(name);
    let (artist, title) = pair(&all, artists, titles);
    let mut read = Album {
        artist: artist.is_some(),
        title: title.is_some(),
        ..Default::default()
    };
    let taken = |at: usize| {
        let within = |r: &Option<Range<usize>>| r.as_ref().is_some_and(|r| r.contains(&at));
        within(&artist) || within(&title)
    };
    // Everything that is said beside artist and title, at its own place.
    let mut beside = name.clone().into_bytes();
    for (at, word) in all.iter().enumerate() {
        if taken(at) {
            beside[word.at.clone()].fill(b' ');
        }
    }
    let beside = String::from_utf8(beside).unwrap_or_default();
    let number = |found: Option<regex::Match<'_>>| found.and_then(|m| m.as_str().parse().ok());

    let years: Vec<u16> = all
        .iter()
        .enumerate()
        .filter(|(at, w)| !taken(*at) && YEAR.is_match(&w.plain))
        .filter_map(|(_, w)| w.plain.parse().ok())
        .collect();
    // In a scene name the year of this edition stands last.
    read.year = years.last().copied();
    read.many = MANY.is_match(&beside) || SPAN.is_match(&beside);
    if let Some(sound) = SOUND.captures(&beside) {
        read.bits = number(sound.get(1).or(sound.get(2)));
        read.kilohertz = number(sound.get(3));
    }
    if read.kilohertz.is_none() {
        read.kilohertz = HERTZ.captures(&beside).and_then(|h| number(h.get(1)));
    }
    read.discs = DISCS.captures(&beside).and_then(|d| number(d.get(1)));

    let mut front = beside.len();
    if let Some(last) = GROUP.captures(name).and_then(|g| g.get(1)) {
        let plain = last.as_str().to_lowercase();
        let known = PLAIN.contains(&plain.as_str())
            || NOTES.contains(&plain.as_str())
            || plain.chars().all(|c| c.is_ascii_digit());
        let free = all
            .iter()
            .enumerate()
            .all(|(at, w)| w.at.start < last.start() || !taken(at));
        if !known && free {
            read.group = Some(last.as_str().replace(' ', "_"));
            front = last.start();
        }
    }
    let left: Vec<&Word> = all
        .iter()
        .enumerate()
        .filter(|(at, w)| !taken(*at) && w.at.start < front)
        .map(|(_, w)| w)
        .collect();
    let has = |some: &[&str]| left.iter().any(|w| some.contains(&w.plain.as_str()));
    let lossless = has(&[
        "flac", "alac", "ape", "wav", "wavpack", "lossless", "webflac", "dsd", "sacd",
    ]);
    let quick = QUICK.captures(&beside[..front]);
    let lossy = has(&[
        "mp3", "aac", "m4a", "ogg", "opus", "vorbis", "cbr", "vbr", "kbps",
    ]) || quick.is_some();
    let rate = RATE
        .captures(&beside[..front])
        .and_then(|r| r[1].parse::<u16>().ok());
    read.lossless = match (lossless || read.bits.is_some_and(|b| b > 16), lossy) {
        (true, _) => Some(true),
        (_, true) => Some(false),
        _ => rate.filter(|r| *r == 320).map(|_| false),
    };
    if read.lossless == Some(false) {
        read.rate = rate.or(
            match quick.as_ref().and_then(|q| Some(q.get(1)?.as_str())) {
                Some("0") => Some(245),
                Some("1") => Some(225),
                Some("2") => Some(190),
                _ => None,
            },
        );
    }
    let medium = |w: &&Word| match w.plain.as_str() {
        "vinyl" | "lp" => Some(Medium::Vinyl),
        "sacd" | "dvda" | "bluray" => Some(Medium::HighDisc),
        "web" | "webflac" | "qobuz" | "tidal" | "deezer" | "bandcamp" | "itunes" => {
            Some(Medium::Web)
        }
        "cassette" | "tape" => Some(Medium::Cassette),
        "cd" | "cda" | "cdda" | "cdr" | "cds" | "cdm" | "cdep" | "cdrip" => Some(Medium::Cd),
        word => {
            let kind = word.trim_start_matches(|c: char| c.is_ascii_digit());
            match kind.len() < word.len() {
                true if matches!(kind, "cd" | "cds") => Some(Medium::Cd),
                true if matches!(kind, "lp" | "lps") => Some(Medium::Vinyl),
                _ => None,
            }
        }
    };
    read.medium = left.iter().find_map(medium);
    let guests = guests(name, &all, &artist, &title);
    for (at, word) in all.iter().enumerate() {
        if taken(at) || word.at.start >= front {
            continue;
        }
        let plain = word.plain.as_str();
        let technical = PLAIN.contains(&plain)
            || medium(&word).is_some()
            || QUICK.is_match(plain)
            || plain.chars().any(|c| c.is_ascii_digit()) && plain.len() < 7;
        if NOTES.contains(&plain) {
            read.notes.push(plain.to_owned());
        } else if guests[at] {
            read.guests.push(plain.to_owned());
        } else if !technical && !numbered(name, &all, at) {
            read.rest.push(plain.to_owned());
        }
    }
    read
}
