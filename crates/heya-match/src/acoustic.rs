//! Judge fingerprint scores supplied by the caller.
use crate::reason;
use crate::{
    Answer, Candidate, File, Fingerprint, Folder,
    evidence::album_name,
    versions::{Rule, SAME_CUT_MS, words as version_words},
};
use std::collections::BTreeSet;
use uuid::Uuid;
pub fn name(value: &str) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('’', "'")
        .to_lowercase()
}

pub fn title_words(value: &str) -> Vec<&str> {
    let mut words: Vec<_> = value.split_whitespace().collect();
    if words.len() > 1 && matches!(words[0], "a" | "an") {
        words.remove(0);
    }
    if words.len() >= 3 && words.last().is_some_and(|n| n.parse::<u16>().is_ok()) {
        let part = words.len() - 2;
        if matches!(words[part], "part" | "pt") {
            words.remove(part);
        }
    }
    for word in &mut words {
        if *word == "grey" {
            *word = "gray";
        }
    }
    words
}

pub fn title_title(value: &str) -> String {
    // A title can end in a Roman numeral.
    // Convert only a trailing parenthesized numeral and preserve its value.
    const PARTS: [&str; 10] = ["I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
    let normalized = if let Some((title, part)) = value
        .trim()
        .strip_suffix(')')
        .and_then(|text| text.rsplit_once(" ("))
        && !title.is_empty()
        && let Some(index) = PARTS.iter().position(|&roman| roman == part)
    {
        name(&format!("{title} {}", index + 1))
    } else {
        name(value)
    };
    normalized
        .strip_prefix("the ")
        .unwrap_or(&normalized)
        .replace(['\'', '’'], "")
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn same_title(left: &str, right: &str) -> bool {
    let left = title_title(&left.replace('&', " and "));
    let right = title_title(&right.replace('&', " and "));
    !left.is_empty() && title_words(&left) == title_words(&right)
}
const MIN_SCORE: f64 = 0.9;
const MAX_DELTA_MS: u64 = SAME_CUT_MS;

/// Version words that also count at the bare end of a title.
const SUFFIXES: &[&str] = &["remix", "mix", "edit"];
const AUDIO: &[&str] = &[
    "aac", "aif", "aiff", "alac", "ape", "dsf", "flac", "m4a", "m4b", "mp3", "oga", "ogg", "opus",
    "wav", "wma", "wv",
];

/// What the library knows about one track file.
#[derive(Default)]
pub struct Local {
    pub title: Option<String>,
    /// File name without its directory and extension.
    pub stem: String,
    pub artist: Option<String>,
    pub duration_ms: i64,
    pub mbid: Option<Uuid>,
    pub album_title: String,
    /// The catalog title and release group of an album that is already bound.
    pub bound: Option<(String, Option<Uuid>)>,
}

pub struct Assessment {
    pub score: f64,
    pub delta_ms: Option<u64>,
    pub agreed: Vec<&'static str>,
    pub held: Vec<&'static str>,
}

impl Assessment {
    /// The sound and the length agree. Only such a candidate is worth a review.
    pub fn plausible(&self) -> bool {
        self.score >= MIN_SCORE && self.delta_ms.is_some_and(|delta| delta <= MAX_DELTA_MS)
    }

    pub fn passes(&self) -> bool {
        self.plausible() && self.held.is_empty()
    }
}

pub enum Verdict {
    /// No candidate has both the score and the length.
    Miss,
    Review,
    Accept {
        index: usize,
        alternatives: usize,
    },
}

/// Lowercase words, with the usual abbreviation of “remix” spelled out.
fn words(value: &str) -> Vec<String> {
    value
        .replace(['\'', '’'], "")
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(|word| match word {
            "rmx" => "remix".to_owned(),
            word => word.to_owned(),
        })
        .collect()
}

fn credit_word(word: &str) -> bool {
    matches!(word, "feat" | "ft" | "featuring")
}

fn version_word(word: &str) -> bool {
    // "Sped" and "cappella" are halves of words that stand apart.
    matches!(word, "sped" | "cappella")
        || version_words(word)
            .iter()
            .any(|word| word.rule() != Rule::Prefer)
}

/// The base of a title and its bracketed parts.
fn brackets(value: &str) -> (String, Vec<String>) {
    let (mut base, mut inner, mut parts) = (String::new(), String::new(), Vec::new());
    let mut depth = 0u32;
    for c in value.chars() {
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                if depth == 1 {
                    continue;
                }
            }
            ')' | ']' | '}' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    parts.push(std::mem::take(&mut inner));
                    base.push(' ');
                    continue;
                }
            }
            _ => {}
        }
        if depth == 0 {
            base.push(c);
        } else {
            inner.push(c);
        }
    }
    if !inner.is_empty() {
        parts.push(inner);
    }
    (base, parts)
}

/// A title without guest credits, which do not change the song.
fn bare_title(value: &str) -> String {
    let mut out = value.to_owned();
    for part in brackets(value).1 {
        let found = words(&part);
        if found.first().is_some_and(|w| credit_word(w)) && !found.iter().any(|w| version_word(w)) {
            for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
                out = out.replace(&format!("{open}{part}{close}"), " ");
            }
        }
    }
    let lower = out.to_ascii_lowercase();
    if let Some(at) = [" feat. ", " feat ", " ft. ", " featuring "]
        .iter()
        .filter_map(|mark| lower.find(mark))
        .min()
        // Keep a version that follows the guest names.
        && !words(&out[at..]).iter().any(|w| version_word(w))
    {
        out.truncate(at);
    }
    words(&out).join(" ")
}

fn year(word: &str) -> bool {
    word.len() == 4 && word.parse::<u16>().is_ok_and(|n| (1900..2100).contains(&n))
}

/// The versions that a title names. `anywhere` also counts words of the title
/// itself. Both sides of a comparison must then use it, so that a song whose
/// name holds such a word agrees with itself.
fn versions(value: &str, anywhere: bool, dashes: bool) -> BTreeSet<String> {
    let (mut base, mut parts) = brackets(value);
    if dashes
        && let Some((head, tail)) = [" - ", " – ", " — "]
            .iter()
            .filter_map(|mark| base.split_once(mark))
            .max_by_key(|(_, tail)| tail.len())
    {
        parts.push(tail.to_owned());
        base = head.to_owned();
    }
    let mut found = BTreeSet::new();
    for part in parts {
        let mut part = words(&part);
        if let Some(at) = part.iter().position(|w| credit_word(w))
            && !part[at..].iter().any(|w| version_word(w))
        {
            part.truncate(at);
        }
        // "Original Mix" says nothing, and a remaster or a clean cut is the
        // same recording.
        let said = version_words(&part.join(" "));
        let silent = !said.is_empty() && said.iter().all(|w| w.rule() == Rule::Prefer)
            || said.is_empty() && part.iter().any(|w| w == "original");
        if !silent && part.iter().any(|w| version_word(w) || year(w)) {
            found.extend(
                part.iter()
                    .filter(|w| version_word(w))
                    .map(|w| format!("word {w}")),
            );
            found.insert(format!("part {}", part.join(" ")));
        }
    }
    let base = words(&base);
    if anywhere {
        found.extend(
            base.iter()
                .filter(|w| version_word(w))
                .map(|w| format!("word {w}")),
        );
    } else if base.len() > 1
        && let Some(last) = base.last()
        && SUFFIXES.contains(&last.as_str())
    {
        found.insert(format!("word {last}"));
    }
    found
}

/// An empty title, a file name or a placeholder such as “Track 01”.
fn junk(title: &str, stem: &str) -> bool {
    let title = title.trim().to_lowercase();
    if title.is_empty()
        || title
            .rsplit_once('.')
            .is_some_and(|(_, ext)| AUDIO.contains(&ext))
    {
        return true;
    }
    let numbered = |rest: &str| {
        rest.chars()
            .all(|c| c.is_ascii_digit() || " ._-#".contains(c))
    };
    if [
        "track",
        "audiotrack",
        "audio track",
        "piste",
        "pista",
        "titel",
        "untitled",
        "unknown track",
        "unknown",
    ]
    .iter()
    .any(|label| title.strip_prefix(label).is_some_and(numbered))
    {
        return true;
    }
    if title.starts_with('0') && title.len() <= 3 && numbered(&title) {
        return true;
    }
    // A title copied from a file name keeps its number or its underscores.
    title == stem.trim().to_lowercase()
        && ((title.contains('_') && !title.contains(' '))
            || title
                .split_once([' ', '-', '.', '_'])
                .is_some_and(|(n, rest)| {
                    n.len() >= 2
                        && n.chars().all(|c| c.is_ascii_digit())
                        && (n.starts_with('0') || rest.trim_start().starts_with(['-', '.']))
                }))
}

fn name_words(value: &str) -> BTreeSet<String> {
    words(value)
        .into_iter()
        .filter(|w| !matches!(w.as_str(), "and" | "x" | "vs") && !credit_word(w))
        .collect()
}

fn artist_agrees(local: &str, credits: &[String]) -> bool {
    let all = name_words(&credits.join(" "));
    let whole = words(local);
    let main: Vec<_> = whole
        .iter()
        .take_while(|w| !credit_word(w))
        .cloned()
        .collect();
    !all.is_empty()
        && (name_words(local) == all
            || credits.iter().any(|credit| {
                let credit = words(credit);
                !credit.is_empty() && (credit == whole || credit == main)
            }))
}

/// The local artist, unless the library has only a placeholder.
fn known_artist(local: &Local) -> Option<&str> {
    local.artist.as_deref().filter(|name| {
        !matches!(
            words(name).join(" ").as_str(),
            "" | "various" | "various artists" | "unknown" | "unknown artist"
        )
    })
}

fn bound_group(local: &Local, recording: &Fingerprint) -> bool {
    local
        .bound
        .as_ref()
        .and_then(|(_, id)| *id)
        .is_some_and(|id| recording.release_groups.iter().any(|g| g.0 == id))
}

pub fn assess(local: &Local, recording: &Fingerprint) -> Assessment {
    let delta_ms = recording
        .recording
        .duration_ms
        .map(|ms| ms.abs_diff(local.duration_ms));
    let title = local.title.as_deref().unwrap_or_default();
    let junk = junk(title, &local.stem);
    let artist = known_artist(local);
    let mut agreed = Vec::new();
    let mut held = Vec::new();
    if recording.score < MIN_SCORE {
        held.push(reason::SCORE);
    }
    match delta_ms {
        Some(delta) if delta <= MAX_DELTA_MS => agreed.push(reason::DURATION),
        _ => held.push(reason::DURATION),
    }
    if !junk {
        if same_title(&bare_title(title), &bare_title(&recording.recording.title)) {
            agreed.push(reason::TITLE);
        } else {
            held.push(reason::TITLE);
        }
    }
    match artist.filter(|_| !recording.recording.artists.is_empty()) {
        Some(name) if artist_agrees(name, &recording.recording.artists) => {
            agreed.push(reason::ARTIST)
        }
        Some(_) => held.push(reason::ARTIST),
        // Without a title, the artist is the only name left to compare.
        None if junk => held.push(reason::ARTIST),
        None => {}
    }
    let mut mine = versions(title, !junk, true);
    // The file name can say what the tag leaves out.
    mine.extend(versions(&local.stem, false, false));
    if mine != versions(&recording.recording.title, !junk, true) {
        held.push(reason::VERSION);
    }
    if let Some(mbid) = local.mbid {
        if mbid_of(recording) == Some(mbid) {
            agreed.push(reason::RECORDING_ID);
        } else {
            held.push(reason::RECORDING_ID);
        }
    }
    let named = recording.release_groups.iter().any(|g| {
        same_title(&g.1, &local.album_title)
            || local
                .bound
                .as_ref()
                .is_some_and(|(title, _)| same_title(&g.1, title))
    });
    if bound_group(local, recording) || named {
        agreed.push(reason::ALBUM);
    } else if local.bound.is_some() && !recording.release_groups.is_empty() {
        held.push(reason::ALBUM);
    }
    Assessment {
        score: recording.score,
        delta_ms,
        agreed,
        held,
    }
}

/// How strongly the albums of a recording point at the local album.
fn album_rank(local: &Local, recording: &Fingerprint) -> u8 {
    if bound_group(local, recording) {
        0
    } else if recording
        .release_groups
        .iter()
        .any(|g| same_title(&g.1, &local.album_title))
    {
        1
    } else {
        2
    }
}

/// Judge all candidates together. Several recordings of one song are usual.
/// Two songs that both pass are not.
pub fn judge(local: &Local, hits: &[Fingerprint]) -> Verdict {
    let assessed: Vec<_> = hits
        .iter()
        .enumerate()
        .map(|(index, hit)| (index, hit, assess(local, hit)))
        .collect();
    let passing: Vec<_> = assessed.iter().filter(|row| row.2.passes()).collect();
    let songs: BTreeSet<_> = passing
        .iter()
        .map(|(_, recording, _)| {
            (
                bare_title(&recording.recording.title),
                name_words(&recording.recording.artists.join(" ")),
                versions(&recording.recording.title, true, true),
            )
        })
        .collect();
    if songs.len() == 1
        && let Some(best) = passing.iter().min_by_key(|(_, recording, result)| {
            (
                album_rank(local, recording),
                result.delta_ms,
                mbid_of(recording),
            )
        })
    {
        return Verdict::Accept {
            index: best.0,
            alternatives: passing.len() - 1,
        };
    }
    if assessed.iter().any(|row| row.2.plausible()) {
        Verdict::Review
    } else {
        Verdict::Miss
    }
}

fn mbid_of(hit: &Fingerprint) -> Option<Uuid> {
    hit.recording.ids.get("musicbrainz")?.parse().ok()
}

pub fn choose(folder: &Folder, album: Option<&Candidate>, file: &File) -> Answer {
    let local = Local {
        title: Some(file.title.clone()),
        stem: file.stem.clone(),
        artist: (!file.artists.is_empty()).then(|| file.artists.join(" & ")),
        duration_ms: file.duration_ms.unwrap_or_default(),
        mbid: file.ids.get("musicbrainz").and_then(|id| id.parse().ok()),
        album_title: album_name(folder).into(),
        bound: album.map(|a| {
            (
                a.title.clone(),
                if a.is_group { Some(a.id) } else { a.group },
            )
        }),
    };
    let hits = &file.fingerprints;
    match judge(&local, hits) {
        Verdict::Miss => Answer::none(reason::FINGERPRINT_MISS),
        Verdict::Review => {
            let mut reasons = BTreeSet::new();
            for hit in hits {
                let evidence = assess(&local, hit);
                if evidence.plausible() {
                    reasons.extend(evidence.held);
                }
            }
            let mut answer = Answer::review(reason::FINGERPRINT_REVIEW);
            answer.reasons.extend(reasons);
            answer
        }
        Verdict::Accept {
            index,
            alternatives,
        } => {
            let mut answer = Answer::matched(hits[index].recording.id, reason::FINGERPRINT);
            answer.reasons.extend(assess(&local, &hits[index]).agreed);
            if alternatives > 0 {
                answer.reasons.push(reason::ALTERNATIVES)
            }
            answer
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn differs(local: &str, remote: &str) -> bool {
        versions(local, true, true) != versions(remote, true, true)
    }

    #[test]
    fn versions_compare_both_sides() {
        for (local, remote) in [
            ("Song (Remix)", "Song"),
            ("Song", "Song (Live)"),
            ("Song - Radio Edit", "Song"),
            ("Song (2023 Rmx)", "Song (Remix)"),
            ("Song (Tilo Remix)", "Song (Oren Remix)"),
            ("Song (Sped Up)", "Song"),
            ("Song Remix", "Song"),
            ("Song [Instrumental]", "Song"),
            ("Song (2011)", "Song (2019)"),
        ] {
            assert!(differs(local, remote), "{local} / {remote}");
        }
        for (local, remote) in [
            ("Live and Spin Ink", "Live and Spin Ink"),
            ("Cover the Reed", "Cover the reed"),
            ("Song (Radio Edit)", "Song - Radio Edit"),
            ("Song (Rmx)", "Song (Remix)"),
            ("Song (feat. Tilo)", "Song"),
            ("Fog Run 2077", "Fog Run 2077"),
        ] {
            assert!(!differs(local, remote), "{local} / {remote}");
        }
    }

    #[test]
    fn placeholders_and_file_names_are_not_titles() {
        for (title, stem) in [
            ("", "a"),
            ("Track 01", "Track 01"),
            ("01", "01"),
            ("01 - Song", "01 - Song"),
            ("some_song_final", "some_song_final"),
            ("song.mp3", "song.mp3"),
        ] {
            assert!(junk(title, stem), "{title}");
        }
        for (title, stem) in [
            ("Song", "Song"),
            ("Song", "01 - Song"),
            ("22", "22"),
            ("7 Wisp Looms", "7 Wisp Looms"),
            ("99 Faint Tiles", "99 Faint Tiles"),
            ("Tracks of Tin Fog", "x"),
        ] {
            assert!(!junk(title, stem), "{title}");
        }
    }

    #[test]
    fn artists_agree_on_whole_names() {
        let both = ["Tilo".to_owned(), "Terra Ticks".to_owned()];
        for local in [
            "Tilo",
            "Tilo & Terra Ticks",
            "Terra Ticks, Tilo",
            "Tilo feat. Yve",
        ] {
            assert!(artist_agrees(local, &both), "{local}");
        }
        for local in ["Terra", "Ticks", "Yve"] {
            assert!(!artist_agrees(local, &both), "{local}");
        }
    }
}
