//! Check which tracks support a release and when a barcode identifies it.
use crate::{
    Candidate as BarcodeRelease, File, Folder, Track as EditionSong,
    evidence::{album_artist, barcode, isrc, plain, recording_code, same_code, unguested},
    versions::{only_fit as near, same_cut},
};
use std::collections::HashSet;
use uuid::Uuid;
pub fn same_title(ours: &str, theirs: &str) -> bool {
    let (mine, other) = (unguested(ours), unguested(theirs));
    plain(ours) == plain(theirs)
        || mine == other
        || unversioned(ours).is_some_and(|stem| stem == other)
        || unversioned(theirs).is_some_and(|stem| stem == mine)
}

fn unversioned(title: &str) -> Option<String> {
    let title = title.trim();
    let end = if title.ends_with([')', ']']) {
        title.rfind([if title.ends_with(')') { '(' } else { '[' }])?
    } else {
        title.rfind(" - ")?
    };
    Some(unguested(&title[..end])).filter(|stem| !stem.is_empty())
}
/// Whether every file has its own song on this release.
pub fn on_release(ours: &[(String, Option<i64>)], release: &[EditionSong]) -> bool {
    !ours.is_empty() && held(ours, release).len() == ours.len()
}

/// The songs of this release that a file here is, by title and by length.
/// A version such as "(Extended Mix)" is part of the title, and a song without
/// a length on either side proves nothing. A single song proves less, so its
/// length has to be closer.
pub fn held(ours: &[(String, Option<i64>)], release: &[EditionSong]) -> HashSet<usize> {
    let mut used = HashSet::new();
    for (title, length) in ours {
        if let Some(length) = *length {
            let title = name(title);
            let song = release
                .iter()
                .enumerate()
                .filter(|(at, song)| !used.contains(at) && name(&song.title) == title)
                .filter_map(|(at, song)| Some((song.duration_ms?, at)))
                .filter(|(theirs, _)| match ours.len() {
                    1 => same_cut(length, *theirs),
                    _ => near(length, *theirs),
                })
                .min_by_key(|(theirs, _)| theirs.abs_diff(length))
                .map(|(_, at)| at);
            used.extend(song);
        }
    }
    used
}

/// A title without the names of its guests, however they are written. The words
/// of a version stay.
fn name(title: &str) -> String {
    let mut text = title.to_lowercase().replace('&', " and ");
    for (open, close) in [("(with ", ')'), ("[with ", ']')] {
        while let Some(at) = text.find(open)
            && let Some(end) = text[at..].find(close)
        {
            text.replace_range(at..=at + end, "");
        }
    }
    // "feat. Someone" outside brackets ends where a version begins.
    for marker in [" feat. ", " feat ", " ft. ", " ft "] {
        if let Some(at) = text.find(marker) {
            let rest = &text[at + marker.len()..];
            let end = [" (", " [", " - "]
                .iter()
                .filter_map(|next| rest.find(next))
                .min()
                .unwrap_or(rest.len());
            text.replace_range(at..at + marker.len() + end, "");
        }
    }
    unguested(&text)
}

/// An album number can be copied to unrelated files. Require a song with
/// both an identity and a length on this edition. Unknowns cast no vote.
#[must_use]
pub fn supports_identifier(files: &[File], tracks: &[EditionSong]) -> bool {
    identifier_agrees(files, tracks) == Some(true)
}

/// None means the songs give no evidence for or against the number.
pub(crate) fn identifier_agrees(files: &[File], tracks: &[EditionSong]) -> Option<bool> {
    if !tracks
        .iter()
        .any(|t| t.duration_ms.is_some_and(|ms| ms > 0))
    {
        return None;
    }
    let songs: Vec<_> = tracks
        .iter()
        .map(|track| {
            let titles: Vec<_> = std::iter::once(&track.title)
                .chain(&track.aliases)
                .map(|title| name(title))
                .filter(|title| !title.is_empty())
                .collect();
            let codes: Vec<_> = track
                .ids
                .get("isrc")
                .into_iter()
                .flat_map(|value| value.split([';', '/', ',']))
                .filter_map(isrc)
                .collect();
            (titles, codes, track.duration_ms)
        })
        .collect();
    let mut found = false;
    let mut against = 0;
    for file in files {
        let Some(length) = file.duration_ms.filter(|ms| *ms > 0) else {
            continue;
        };
        let title = name(&file.title);
        let code = recording_code(file);
        if title.is_empty() && code.is_none() {
            continue;
        }
        let mut uncertain = false;
        let agrees = songs.iter().any(|(titles, codes, duration)| {
            if !titles.contains(&title) && !code.as_ref().is_some_and(|id| codes.contains(id)) {
                let named = !title.is_empty() && !titles.is_empty();
                let coded = code.is_some() && !codes.is_empty();
                uncertain |= !named && !coded;
                return false;
            }
            let Some(theirs) = duration.filter(|ms| *ms > 0) else {
                uncertain = true;
                return false;
            };
            near(length, theirs)
        });
        found |= agrees;
        against += usize::from(!agrees && !uncertain);
        if against > files.len() / 2 {
            return Some(false);
        }
    }
    (found || against > 0).then_some(found)
}

/// Whether one of the release's artists, or its whole credit, is a name in the
/// tag or starts with one as a whole word.
pub fn credited(tag: &str, release: &BarcodeRelease) -> bool {
    let words = |name: &str| {
        name.split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_lowercase)
            .collect::<Vec<_>>()
    };
    let whole = release.artists.join(" ");
    let names: Vec<_> = release
        .artists
        .iter()
        .map(String::as_str)
        .chain([whole.as_str()])
        .map(words)
        .collect();
    std::iter::once(tag)
        .chain(tag.split(';'))
        .map(words)
        .any(|ours| !ours.is_empty() && names.iter().any(|theirs| theirs.starts_with(&ours)))
}

/// Whether every file has its own song, by title and by length within a tenth.
pub fn holds(ours: &[(String, Option<i64>)], theirs: &[EditionSong]) -> bool {
    let mut used = HashSet::new();
    ours.iter().all(|(title, length)| {
        let Some(length) = *length else {
            return false;
        };
        let closest = theirs
            .iter()
            .enumerate()
            .filter(|(at, song)| !used.contains(at) && same_title(title, &song.title))
            .filter_map(|(at, song)| Some(((song.duration_ms? - length).abs(), at)))
            .min();
        match closest {
            Some((off, at)) if off <= length / 10 => used.insert(at),
            _ => false,
        }
    })
}

/// Several releases can identify a group only if their full lists agree.
pub fn by_barcode(folder: &Folder, candidates: &[BarcodeRelease]) -> Option<Uuid> {
    let code = barcode(&folder.files)?;
    let songs: Vec<_> = folder
        .files
        .iter()
        .map(|f| (f.title.clone(), f.duration_ms))
        .collect();
    if songs.is_empty() {
        return None;
    }
    let mut fitting = Vec::new();
    for release in candidates {
        if !credited(album_artist(folder), release) {
            continue;
        }
        let Some(edition) = release.editions.iter().find(|e| {
            e.id == release.id && e.barcode.as_deref().is_some_and(|b| same_code(&code, b))
        }) else {
            continue;
        };
        if holds(&songs, &edition.songs) && supports_identifier(&folder.files, &edition.songs) {
            fitting.push((release, &edition.songs));
        }
    }
    barcode_target(
        fitting
            .iter()
            .map(|(r, list)| (r.id, r.group, list.as_slice())),
    )
}

/// Select one release or the common group of otherwise identical barcode results.
pub fn barcode_target<'a>(
    mut releases: impl Iterator<Item = (Uuid, Option<Uuid>, &'a [EditionSong])>,
) -> Option<Uuid> {
    let (first, group, list) = releases.next()?;
    let titles = |songs: &[EditionSong]| songs.iter().map(|s| plain(&s.title)).collect::<Vec<_>>();
    let mut target = first;
    for (_, other, songs) in releases {
        if group != other || titles(songs) != titles(list) {
            return None;
        }
        target = group?;
    }
    Some(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_slot_per_file() {
        let track = |title: &str, ms| EditionSong {
            title: title.into(),
            duration_ms: ms,
            ..Default::default()
        };
        let release = [
            track("Rose Axle", Some(100_000)),
            track("Mist Drum", Some(222_000)),
        ];
        for (title, ms, sure, code) in [
            ("Rose Axle", Some(103_000), true, true),
            ("Rose Axle", Some(103_001), false, true),
            ("Rose Axle", Some(111_112), false, false),
            ("Rose Axle (Live)", Some(100_000), false, true),
            ("Rose Axle (feat. Oryn)", Some(100_000), true, true),
            ("Rose Axle", None, false, false),
        ] {
            let file = (title.to_string(), ms);
            let songs = std::slice::from_ref(&file);
            assert_eq!(
                (on_release(songs, &release), holds(songs, &release)),
                (sure, code),
                "{title} {ms:?}"
            );
            let twice = [file.clone(), file];
            assert!(!on_release(&twice, &release));
            assert!(!holds(&twice, &release));
        }
        assert!(!on_release(&[], &release));
        let named = BarcodeRelease {
            artists: vec!["Amber Gale".into(), "Tilo".into()],
            ..Default::default()
        };
        for (tag, yes) in [
            ("Amber", true),
            ("Am", false),
            ("Tilo", true),
            ("Tila; Tilo", true),
            ("", false),
        ] {
            assert_eq!(credited(tag, &named), yes);
        }
    }
}
