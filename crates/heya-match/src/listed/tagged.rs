//! Check recording tags against the other titles on the album.
use super::{base, key, unfeatured};
use crate::reason;
use crate::{
    Answer, Candidate, File, Folder, Recording, evidence,
    versions::{SAME_CUT_MS, only_fit, other_names},
};
/// A file agrees with its own recording almost to the second. An unrelated
/// title that is further off than this is of another song.
const EXACT: i64 = SAME_CUT_MS as i64;

/// Whether a title is in Latin letters. A translated or romanised title keeps
/// the usual leeway in length.
fn latin(title: &str) -> bool {
    !title.chars().any(|c| c.is_alphabetic() && c > '\u{24f}')
}

/// Whether every title of a record names another remixer than the file's.
pub fn another_remixer<'a>(
    file: &str,
    mut titles: impl Iterator<Item = &'a String>,
    album: &str,
) -> bool {
    titles.all(|title| other_names(file, title, album))
}

fn letters_apart(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, c) in a.chars().enumerate() {
        let mut corner = row[0];
        row[0] = i + 1;
        for (j, d) in b.iter().enumerate() {
            let next = (row[j + 1] + 1)
                .min(row[j] + 1)
                .min(corner + usize::from(c != *d));
            corner = std::mem::replace(&mut row[j + 1], next);
        }
    }
    row[b.len()]
}

/// Whether two titles can name one song. This errs towards yes.
pub fn alike(local: &str, other: &str) -> bool {
    let (local, other) = (local.replace('&', " and "), other.replace('&', " and "));
    let (a, b) = (key(&local).0, key(&other).0);
    // A title of signs only says nothing.
    if a.is_empty() || b.is_empty() {
        return true;
    }
    let (one, two) = (base(&local), base(&other));
    if one == two || a.contains(&two) || b.contains(&one) {
        return true;
    }
    let words = |title: &str| {
        let text = unfeatured(title);
        let mut words: Vec<String> = text
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect();
        words.sort();
        words
    };
    let digits = |text: &str| {
        text.chars()
            .filter(char::is_ascii_digit)
            .collect::<String>()
    };
    // A spelling slip, but never another number.
    words(&local) == words(&other)
        || digits(&a) == digits(&b)
            && letters_apart(&a, &b) <= a.chars().count().min(b.chars().count()) / 8
}

pub fn lengths_differ(local: &str, other: &str, ms: Option<i64>, theirs: Option<i64>) -> bool {
    ms.zip(theirs).is_some_and(|(a, b)| {
        let exact = latin(local) && latin(other);
        a > 0 && b > 0 && (!only_fit(a, b) || exact && a.abs_diff(b) > EXACT as u64)
    })
}
pub(crate) fn check(
    folder: &Folder,
    file: &File,
    record: &Recording,
    album: &Candidate,
) -> Option<Answer> {
    if file.manual {
        return None;
    }
    if file.rejected.contains(&record.id) {
        return Some(Answer::review(reason::TAGGED_ID_CONTRADICTS));
    }
    let mbid = record.ids.get("musicbrainz")?;
    let names = || std::iter::once(&record.title).chain(&record.aliases);
    if file.current.is_none() && another_remixer(&file.title, names(), evidence::album_name(folder))
    {
        return Some(Answer::review(reason::TAGGED_ID_CONTRADICTS));
    }
    let tag = file.ids.get("musicbrainz")?;
    if !tag.eq_ignore_ascii_case(mbid)
        && !record
            .merged
            .iter()
            .any(|old| tag.eq_ignore_ascii_case(old))
    {
        return None;
    }
    if names().any(|t| alike(&file.title, t)) {
        return None;
    }
    let listed = || {
        album
            .editions
            .iter()
            .flat_map(|e| &e.songs)
            .filter(|link| link.id.is_some())
    };
    if listed().filter(|l| l.id == Some(record.id)).any(|l| {
        std::iter::once(&l.title)
            .chain(&l.aliases)
            .any(|t| alike(&file.title, t))
    }) {
        return None;
    }
    let far = lengths_differ(
        &file.title,
        &record.title,
        file.duration_ms,
        record.duration_ms,
    );
    let wanted = key(&file.title).0;
    let other = listed().any(|l| {
        l.id != Some(record.id)
            && std::iter::once(&l.title)
                .chain(&l.aliases)
                .any(|t| key(t).0 == wanted)
    });
    (far || other).then(|| Answer::review(reason::TAGGED_ID_CONTRADICTS))
}

#[cfg(test)]
mod remixer_tests {
    use super::another_remixer;

    #[test]
    fn a_record_of_another_remixer_is_not_taken() {
        let refused = |file, titles: &[&str]| {
            let titles: Vec<String> = titles.iter().map(|title| (*title).into()).collect();
            another_remixer(file, titles.iter(), "")
        };
        assert!(refused("Song (Tilo Amber remix)", &["Song (Rivela remix)"]));
        assert!(!refused(
            "Song (Tilo Amber remix)",
            &["Song (Rivela remix)", "Song (Tilo Amber Mix)"]
        ));
        assert!(!refused("Song (Tilo Amber remix)", &["Song"]));
    }
}
