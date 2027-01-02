//! Recognize two versions that share one recording ID.
use super::{letters, parts, takes};
use crate::reason;
use crate::{
    Answer, Candidate, File, Folder, Recording,
    evidence::album_name,
    versions::{Agreement, Word, agreement, same_cut, words},
};
use std::collections::BTreeSet;
use uuid::Uuid;
/// What a file and its record say about the version. A word of the album's
/// title excuses a record that says it, unless a song there says it itself: an
/// album "Live Edition" can hold the studio songs beside the concert's. Only
/// "live" also speaks for a bare file, as on a concert album.
pub fn sides(
    title: &str,
    album: &str,
    songs: &[String],
    record: &BTreeSet<Word>,
) -> (BTreeSet<Word>, BTreeSet<Word>) {
    let mut file = words(title);
    let mut shared = words(album);
    shared.retain(|word| !songs.iter().any(|song| words(song).contains(word)));
    if shared.contains(&Word::Live) {
        file.insert(Word::Live);
    }
    let mut record = record.clone();
    record.retain(|word| file.contains(word) || !shared.contains(word));
    (file, record)
}

/// Whether a record is of another version than the file.
pub fn crossed(
    file: &BTreeSet<Word>,
    record: &BTreeSet<Word>,
    ours_ms: i64,
    record_ms: Option<i64>,
) -> bool {
    agreement(file, record) == Agreement::Other
        && !record_ms.is_some_and(|ms| same_cut(ours_ms, ms))
}

fn plain_words(text: &str) -> String {
    let spaced: String = text
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    format!(
        " {} ",
        spaced.split_whitespace().collect::<Vec<_>>().join(" ")
    )
}

pub fn dj_release(album: &str) -> bool {
    let album = plain_words(album);
    [" dj mix ", " mixed by ", " continuous mix "]
        .iter()
        .any(|mark| album.contains(mark))
}

pub fn live_album(album: &str, release_type: &str, songs: &[String]) -> bool {
    let named = album.to_lowercase();
    if songs
        .iter()
        .any(|song| song.to_lowercase().contains(&named))
    {
        return false;
    }
    let plain = plain_words(album);
    let dated = plain.split(' ').collect::<Vec<_>>().windows(3).any(|w| {
        let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
        digits(w[0], 4) && digits(w[1], 2) && digits(w[2], 2)
            || digits(w[0], 2) && digits(w[1], 2) && digits(w[2], 4)
    });
    dated
        || release_type.eq_ignore_ascii_case("live")
        || words(album).contains(&Word::Live)
        || [" broadcast ", " bootleg "]
            .iter()
            .any(|mark| plain.contains(mark))
}

fn at_place(album: &Candidate, file: &File, id: Uuid, ms: i64) -> bool {
    file.number.is_some()
        && album.editions.iter().flat_map(|e| &e.songs).any(|t| {
            t.id == Some(id)
                && t.disc.unwrap_or(1) == file.disc.unwrap_or(1)
                && t.position == file.number
                && t.duration_ms.is_some_and(|n| same_cut(ms, n))
        })
}
fn two_takes(album: &Candidate, title: &str) -> bool {
    let stem = letters(parts(title).0);
    album.editions.iter().any(|e| {
        e.songs
            .iter()
            .filter(|t| letters(parts(&t.title).0) == stem)
            .filter_map(|t| t.id)
            .collect::<BTreeSet<_>>()
            .len()
            > 1
    })
}

/// The unique take that fits a song assigned to the wrong shared recording.
pub fn replacement<'a>(
    title: &str,
    album_title: &str,
    duration_ms: i64,
    ours: &BTreeSet<Word>,
    current: Uuid,
    versions: &'a [Recording],
) -> Option<&'a Recording> {
    let stem = parts(title).0;
    let fitting = versions
        .iter()
        .filter(|one| one.id != current)
        .filter(|one| one.duration_ms.is_some_and(|ms| same_cut(duration_ms, ms)))
        .filter(|one| letters(parts(&one.title).0) == letters(stem))
        .filter(|one| dj_release(album_title) || !plain_words(&one.note).contains(" dj mix "))
        .filter(|one| {
            agreement(ours, &words(&format!("{} ({})", one.title, one.note))) == Agreement::Same
        })
        .collect();
    let joined = takes::joined(fitting);
    let [take] = joined.as_slice() else {
        return None;
    };
    take.iter()
        .find(|r| takes::on_album(r, album_title))
        .or_else(|| take.first())
        .copied()
}
pub(super) fn check(
    folder: &Folder,
    album: &Candidate,
    file: &File,
    current: &Recording,
) -> Option<Answer> {
    let title = &file.title;
    let duration_ms = file.duration_ms?;
    let album_title = album_name(folder);
    let beside: Vec<_> = folder.files.iter().map(|f| f.title.clone()).collect();
    let held = words(&format!("{} ({})", current.title, current.note));
    let (ours, theirs) = sides(title, album_title, &beside, &held);
    if !crossed(&ours, &theirs, duration_ms, current.duration_ms)
        || at_place(album, file, current.id, duration_ms)
    {
        return None;
    }
    if held.contains(&Word::Live)
        && !ours.contains(&Word::Live)
        && !two_takes(album, title)
        && album
            .editions
            .iter()
            .flat_map(|e| &e.songs)
            .any(|t| t.id == Some(current.id) && words(&t.title).contains(&Word::Live))
    {
        return None;
    }
    if let Some(new) = replacement(
        title,
        album_title,
        duration_ms,
        &ours,
        current.id,
        &file.versions,
    ) && (!live_album(album_title, &album.release_type, &beside)
        || words(&format!("{} [{}]", new.title, new.note)).contains(&Word::Live)
        || two_takes(album, title)
        || at_place(album, file, new.id, duration_ms))
    {
        return Some(Answer::matched(new.id, reason::CROSSED_VERSIONS));
    }
    Some(Answer::review(reason::CROSSED_VERSIONS))
}
#[cfg(test)]
mod tests {
    use super::{crossed, dj_release, live_album, sides};
    use crate::versions::words;

    fn taken(title: &str, album: &str, songs: &[&str], record: &str, ms: Option<i64>) -> bool {
        let songs: Vec<String> = songs.iter().map(|song| (*song).to_owned()).collect();
        let (file, record) = sides(title, album, &songs, &words(record));
        crossed(&file, &record, 224_000, ms)
    }

    #[test]
    fn a_concert_or_a_mix_says_so_in_its_title() {
        let song = ["Ice Ribbons".to_owned()];
        assert!(live_album("Moss Ember - Qlio FM Broadcast 1998", "", &song));
        assert!(live_album("The Vaila 1970-02-13", "", &song));
        assert!(!live_album(
            "Live Till Moss",
            "Single",
            &["Live Till Moss".to_owned()]
        ));
        assert!(!live_album("Yolera", "Album", &song));
        assert!(dj_release("Qinis 7 (Mixed by Mist & Ink)"));
        assert!(!dj_release("Felt Sky"));
    }

    #[test]
    fn a_studio_song_does_not_keep_the_concerts_recording() {
        let album = "15 - Live Edition";
        let both = ["紺の車輪", "Kon no Sharin - Live"];
        let concert = "紺の車輪 (live, 2026-02-11)";
        assert!(taken("紺の車輪", album, &both, concert, None));
        assert!(!taken("Kon no Sharin - Live", album, &both, concert, None));
        // On a concert album whose songs do not say so, the album speaks.
        assert!(!taken("紺の車輪", album, &["紺の車輪"], concert, None));
        // A compilation's name accuses no song, and excuses its records.
        assert!(!taken("Song", "Club Feathers", &["Song"], "Song", None));
        assert!(!taken(
            "Song",
            "The Remixes",
            &["Song"],
            "Song (X remix)",
            None
        ));
        // One tag without the word, the same length to the second.
        assert!(!taken(
            "Ash Knots",
            "A",
            &[],
            "Ash Knots (live)",
            Some(224_400)
        ));
        assert!(taken(
            "Glass Ember (live)",
            "A",
            &[],
            "Glass Ember",
            Some(196_000)
        ));
    }
}
