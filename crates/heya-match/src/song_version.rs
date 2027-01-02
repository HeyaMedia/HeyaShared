//! Replace a matched song only when another version fits clearly better.
pub mod crossed;
pub mod rules;
pub mod takes;
use crate::reason;
use crate::{
    Answer, Candidate, EditionChoice, File, Folder, Recording,
    evidence::{album_name, everyone},
    versions::{FAR_MS, SAME_ENTRY_MS, same_cut},
};
use std::collections::HashSet;
use uuid::Uuid;
pub fn parts(title: &str) -> (&str, Vec<String>) {
    const USUAL: [&str; 6] = [
        "originalmix",
        "original",
        "albumversion",
        "explicit",
        "clean",
        "remastered",
    ];
    let mut stem = title.trim();
    let mut versions = Vec::new();
    loop {
        let open = match stem.chars().last() {
            Some(')') => stem.rfind('(').map(|at| (at, 1)),
            Some(']') => stem.rfind('[').map(|at| (at, 1)),
            _ => stem.rfind(" - ").map(|at| (at, 3)),
        };
        let Some((at, width)) = open.filter(|(at, _)| !stem[..*at].trim().is_empty()) else {
            return (stem, versions);
        };
        let named = letters(&stem[at + width..]);
        let guest = ["feat", "ft", "with"]
            .iter()
            .any(|word| named.starts_with(word));
        if !named.is_empty() && !guest && !USUAL.contains(&named.as_str()) {
            versions.push(named);
        }
        stem = stem[..at].trim_end();
    }
}

pub fn letters(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn concert(folder: &Folder) -> bool {
    album_name(folder)
        .split(|c: char| !c.is_alphanumeric() && c != '_')
        .any(|w| w.eq_ignore_ascii_case("live"))
        || folder
            .files
            .iter()
            .filter(|f| {
                f.current
                    .as_ref()
                    .is_some_and(|r| r.note.to_lowercase().starts_with("live"))
            })
            .count()
            * 2
            > folder.files.len()
}
fn shifted(folder: &Folder, sign: i64) -> bool {
    let offsets: Vec<_> = folder
        .files
        .iter()
        .filter_map(|f| {
            Some((f.current.as_ref()?.duration_ms? - f.duration_ms.filter(|ms| *ms > 0)?) * sign)
        })
        .collect();
    offsets.len() >= 4
        && offsets
            .iter()
            .filter(|ms| **ms > SAME_ENTRY_MS as i64 && **ms <= FAR_MS as i64)
            .count()
            * 2
            > offsets.len()
}

/// Which sources can provide a better recording, in addition to the file position.
pub struct Search {
    pub allowed: bool,
    pub named: bool,
    pub store: bool,
    pub others: bool,
    pub usual: bool,
}
impl Search {
    pub fn new(facts: &rules::File, searched: bool, judged: bool, shifted: bool) -> Self {
        let differs = facts.disagrees();
        let off = facts.duration_ms.abs_diff(facts.record_ms);
        let far = off > (facts.duration_ms.unsigned_abs() / 10).max(FAR_MS);
        let usual = differs || far && !searched;
        let allowed = (differs || searched || far || judged)
            && (differs || !shifted || off <= SAME_ENTRY_MS || off > FAR_MS);
        Self {
            allowed,
            named: differs || judged && !searched,
            store: differs || searched,
            others: usual || far,
            usual,
        }
    }
}
pub fn check(
    folder: &Folder,
    album: &Candidate,
    edition: &EditionChoice,
    file: &File,
    current: &Recording,
) -> Answer {
    if file.manual {
        return Answer::matched(current.id, reason::MANUAL);
    }
    if file.shared
        && let Some(answer) = crossed::check(folder, album, file, current)
    {
        return answer;
    }
    let (Some(ms), Some(record_ms)) = (file.duration_ms.filter(|ms| *ms > 0), current.duration_ms)
    else {
        return Answer::matched(current.id, reason::CURRENT);
    };
    if same_cut(ms, record_ms) {
        return Answer::matched(current.id, reason::CURRENT);
    }
    let facts = rules::File {
        title: &file.title,
        album: album_name(folder),
        duration_ms: ms,
        record_title: &current.title,
        record_note: &current.note,
        record_ms,
        concert: concert(folder),
    };
    let keep = || Answer::matched(current.id, reason::VERSION_DIFFERS);
    let listed = album
        .editions
        .iter()
        .find(|e| Some(e.id) == edition.id)
        .map_or(&[][..], |e| &e.songs[..]);
    let titles = [facts.album, &album.title];
    let place = |id, titled| takes::Place {
        listed: listed.iter().any(|t| t.id == Some(id)),
        titled,
    };
    let from = place(
        current.id,
        (!current.albums.is_empty()).then(|| titles.iter().any(|a| takes::near_album(current, a))),
    );
    let mut tried = HashSet::from([current.id]);
    let mut may_move = |id: Uuid| {
        if !tried.insert(id) || file.rejected.contains(&id) {
            return false;
        }
        let record = file
            .versions
            .iter()
            .chain(&file.candidates)
            .find(|r| r.id == id);
        let (title, note, length) = if let Some(r) = record {
            (&r.title, &r.note, r.duration_ms)
        } else if let Some(t) = listed.iter().find(|t| t.id == Some(id)) {
            (&t.title, &t.note, t.duration_ms)
        } else {
            return false;
        };
        if !length.is_some_and(|ms| facts.better(title, note.trim(), ms)) {
            return false;
        }
        let to = place(
            id,
            record.map(|r| titles.iter().any(|a| takes::on_album(r, a))),
        );
        facts.holds_other() || !takes::leaves(from, to)
    };
    if let Some(id) = file.proposed {
        return if may_move(id) {
            Answer::matched(id, reason::VERSION_PROPOSED)
        } else {
            keep()
        };
    }

    let search = Search::new(
        &facts,
        file.ids.contains_key("musicbrainz") && file.ids.contains_key("deezer"),
        matches!(edition.fit, "all" | "most"),
        shifted(folder, (record_ms - ms).signum()),
    );
    if !search.allowed {
        return keep();
    }
    for id in listed
        .iter()
        .filter(|t| {
            file.number.is_some()
                && file.number == t.position
                && file.disc.unwrap_or(1) == t.disc.unwrap_or(1)
        })
        .filter_map(|t| t.id)
    {
        if may_move(id) {
            return Answer::matched(id, reason::VERSION_PLACE);
        }
    }
    let stem = letters(parts(&file.title).0);
    if search.named {
        let named: Vec<_> = listed
            .iter()
            .filter(|t| {
                letters(parts(&t.title).0) == stem
                    && t.duration_ms.is_some_and(|other| same_cut(ms, other))
            })
            .filter_map(|t| t.id)
            .filter(|id| may_move(*id))
            .collect();
        if let [only] = named.as_slice() {
            return Answer::matched(*only, reason::VERSION_TITLE);
        }
    }
    if search.store
        && let Some(number) = file.ids.get("deezer")
        && let Some(r) = file
            .versions
            .iter()
            .find(|r| r.ids.get("deezer") == Some(number))
        && may_move(r.id)
    {
        return Answer::matched(r.id, reason::VERSION_STORE);
    }
    if search.others
        && let Some(id) = other(&facts, &file.versions, current, search.usual)
        && may_move(id)
    {
        return Answer::matched(id, reason::VERSION_TAKE);
    }
    keep()
}

pub fn on_named_album(song: &rules::File, versions: &[Recording]) -> Option<Uuid> {
    let candidates = versions;
    let (stem, versions) = parts(song.title);

    let fitting = candidates
        .iter()
        .filter(|r| {
            r.duration_ms
                .is_some_and(|ms| same_cut(song.duration_ms, ms))
        })
        .filter(|r| {
            let (theirs, _) = parts(&r.title);
            let named = letters(&format!("{} {}", r.title, r.note));
            letters(theirs) == letters(stem) && versions.iter().all(|v| named.contains(v))
        })
        .collect();
    if let [only] = takes::joined(fitting).as_slice()
        && let Some(one) = only.iter().find(|r| takes::on_album(r, song.album))
    {
        return Some(one.id);
    }
    None
}
fn other(
    song: &rules::File,
    versions: &[Recording],
    current: &Recording,
    usual: bool,
) -> Option<Uuid> {
    if usual && let Some(id) = on_named_album(song, versions) {
        return Some(id);
    }
    let one = takes::take(song, versions)?;

    current
        .artists
        .iter()
        .any(|name| !name.starts_with('[') && !everyone(name) && one.artists.contains(name))
        .then_some(one.id)
}
