//! Match a folder of songs against supplied catalog records.
//!
//! All evidence belongs to the caller. The rules never open a file or contact a service.
mod acoustic;
mod edition;
mod evidence;
mod listed;
mod model;
mod reason;
mod release;
pub mod rules;
mod song_version;
mod storefront;
mod versions;

pub use model::*;
pub use reason::ALL_REASONS;
use std::collections::{BTreeSet, HashMap};
use uuid::Uuid;

const RULES_VERSION: u32 = 1;

/// Compare one album at a time. Songs in the decision follow the order of the files.
/// A record ID identifies a catalog entry even when no provider lists a MusicBrainz ID.
#[must_use]
pub fn match_folder(folder: &Folder, candidates: &[Candidate]) -> Decision {
    let mut album = storefront::album(folder, candidates);
    let selected = selected_record(folder, candidates, album.outcome);
    let record = selected.as_deref();
    let edition = match record {
        Some(record) => edition::choose(folder, record),
        None => EditionChoice {
            id: None,
            fit: "unjudged",
            fitting: 0,
            tied: false,
        },
    };
    if let (Some(record), Some(id)) = (record, edition.id)
        && !record.is_group
        && !folder.manual
        && id != record.id
        && matches!(edition.fit, "all" | "most")
    {
        album = Answer::matched(id, reason::BETTER_EDITION);
    }

    let songs = recordings(folder, &album, record, &edition);
    Decision {
        rules_version: RULES_VERSION,
        album,
        edition,
        songs,
    }
}

fn selected_record<'a>(
    folder: &Folder,
    candidates: &'a [Candidate],
    outcome: Outcome,
) -> Option<std::borrow::Cow<'a, Candidate>> {
    use std::borrow::Cow;
    let Outcome::Match(id) = outcome else {
        return None;
    };
    if let Some(record) = candidates.iter().find(|r| r.id == id) {
        return Some(Cow::Borrowed(record));
    }
    // Several barcode releases with identical lists can identify their group.
    Some(Cow::Owned(Candidate {
        id,
        is_group: true,
        title: evidence::album_name(folder).into(),
        editions: candidates
            .iter()
            .filter(|r| r.group == Some(id))
            .flat_map(|r| r.editions.iter().cloned())
            .collect(),
        ..Default::default()
    }))
}
fn recordings(
    folder: &Folder,
    album: &Answer,
    record: Option<&Candidate>,
    edition: &EditionChoice,
) -> Vec<Answer> {
    let lists = record.map(|r| listed::Lists::new(folder, r, edition));
    let mut taken: HashMap<Uuid, Vec<&File>> = HashMap::new();
    for file in &folder.files {
        if let Some(current) = &file.current {
            taken.entry(current.id).or_default().push(file)
        }
    }
    let mut songs = Vec::with_capacity(folder.files.len());
    for file in &folder.files {
        let mut answer = if let (Some(record), Some(lists)) = (record, &lists) {
            song(folder, file, record, edition, lists, &taken)
        } else {
            without_album(folder, file, album)
        };
        if answer.outcome == Outcome::Nothing && !file.fingerprints.is_empty() {
            answer = acoustic::choose(folder, record, file);
        }
        if let Outcome::Match(id) = answer.outcome {
            if file.rejected.contains(&id) && !file.manual {
                answer = Answer::review(reason::REFUSED_OR_TAKEN)
            } else if file.current.as_ref().is_none_or(|r| r.id != id) {
                taken.entry(id).or_default().push(file)
            }
        }
        songs.push(answer);
    }
    songs
}
fn without_album(folder: &Folder, file: &File, album: &Answer) -> Answer {
    if album.reasons.contains(&reason::MISSING_LENGTHS_AND_LIST) {
        Answer::review(reason::MISSING_LENGTHS_AND_LIST)
    } else if let Some(record) = &file.current {
        Answer::matched(
            record.id,
            if file.manual {
                reason::MANUAL
            } else {
                reason::CURRENT
            },
        )
    } else if let Some(answer) = tagged(folder, file, &Candidate::default()) {
        answer
    } else if let Some(id) = storefront::without_notes(file) {
        Answer::matched(id, reason::ONLY_CANDIDATE)
    } else if album.outcome == Outcome::Review {
        Answer::review(reason::ALBUM_REVIEW)
    } else {
        Answer::none(reason::NO_ALBUM)
    }
}

fn song(
    folder: &Folder,
    file: &File,
    album: &Candidate,
    edition: &EditionChoice,
    lists: &listed::Lists<'_>,
    taken: &HashMap<Uuid, Vec<&File>>,
) -> Answer {
    if let Some(record) = &file.current {
        return listed::check(folder, file, record, album)
            .unwrap_or_else(|| song_version::check(folder, album, edition, file, record));
    }
    if let Some(answer) = tagged(folder, file, album) {
        return answer;
    }
    let answer = lists.song(folder, file, taken);
    if let Outcome::Match(id) = answer.outcome
        && let Some(record) = file.candidates.iter().find(|r| r.id == id)
        && let Some(refusal) = listed::check(folder, file, record, album)
    {
        return refusal;
    }
    answer
}

/// A provider ID can refer to a merged recording. A padded number is only a clue.
fn tagged(folder: &Folder, file: &File, album: &Candidate) -> Option<Answer> {
    if file.id_gone {
        return None;
    }
    let mut ids = Ids::new();
    if let Some(id) = file.ids.get("musicbrainz").filter(|v| evidence::issued(v)) {
        ids.insert("musicbrainz".into(), id.clone());
    } else {
        for key in ["apple", "deezer"] {
            if let Some(value) = file.ids.get(key) {
                ids.insert(key.into(), value.clone());
            }
        }
    }
    if ids.is_empty() {
        return None;
    }
    let agrees = |id: Uuid, known: &Ids, merged: &[String]| {
        ids.iter().all(|(k, v)| {
            known
                .get(k)
                .is_some_and(|other| v.eq_ignore_ascii_case(other))
                || k == "musicbrainz"
                    && (id.to_string().eq_ignore_ascii_case(v)
                        || merged.iter().any(|old| v.eq_ignore_ascii_case(old)))
        })
    };
    let records = file
        .candidates
        .iter()
        .filter(|r| agrees(r.id, &r.ids, &r.merged));
    let tracks = album
        .editions
        .iter()
        .flat_map(|e| &e.songs)
        .filter(|t| t.id.is_some_and(|id| agrees(id, &t.ids, &[])));
    let choices: BTreeSet<_> = records
        .clone()
        .map(|r| r.id)
        .chain(tracks.clone().filter_map(|t| t.id))
        .collect();
    if choices.len() != 1 {
        return Some(Answer::review(reason::BINDING_CONFLICT));
    }
    let listed;
    let record = if let Some(r) = records.into_iter().next() {
        r
    } else {
        let t = tracks.into_iter().next()?;
        listed = Recording {
            id: t.id?,
            ids: t.ids.clone(),
            title: t.title.clone(),
            aliases: t.aliases.clone(),
            duration_ms: t.duration_ms,
            note: t.note.clone(),
            ..Default::default()
        };
        &listed
    };
    if ids.contains_key("musicbrainz") {
        if let Some(reason) = listed::check(folder, file, record, album) {
            return Some(reason);
        }
    } else if ids.len() == 1
        && let Err(reason) = storefront::store_song(file, record)
    {
        return Some(Answer::review(reason));
    }
    Some(Answer::matched(record.id, reason::IDENTIFIER))
}
