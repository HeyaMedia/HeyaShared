//! Decide which album the supplied records support.
use crate::reason;
use crate::{
    Answer, Candidate, File, Folder, Ids, Recording, Track,
    evidence::*,
    release,
    versions::{SAME_CUT_MS, listed_length, only_fit},
};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;
/// How many of our songs the editions of a record hold.
pub struct Held {
    /// All editions together.
    together: usize,
    /// The one edition that holds the most.
    pub in_one: usize,
    /// An edition is still being fetched.
    pub waiting: bool,
    /// The record lists songs at all.
    songs: bool,
}

/// How a song of ours is found on an edition.
#[derive(Clone, Copy, PartialEq)]
pub enum Compare {
    /// By its title and its length with some leeway.
    Exact,
    /// By its title and its length within seconds.
    Length,
    /// The same, on an edition of any size. Only for an album of a store that
    /// has our name: a loose song of a long album finds its place there.
    Loose,
    /// The same, or by title where the edition gives no length.
    OrTitle,
    /// Both. Only for an album that has our name and a song that does not.
    LooseOrTitle,
    /// By its title without a note. Only for an album that has our name.
    Names,
}

/// Accumulate evidence as the track lists of an album arrive.
pub struct Coverage<'a> {
    ours: &'a [(String, Option<i64>)],
    how: Compare,
    found: Vec<bool>,
    in_one: usize,
    songs: bool,
}
impl<'a> Coverage<'a> {
    pub fn new(ours: &'a [(String, Option<i64>)], how: Compare) -> Self {
        Self {
            ours,
            how,
            found: vec![false; ours.len()],
            in_one: 0,
            songs: false,
        }
    }
    pub fn complete(&self) -> bool {
        self.in_one == self.ours.len()
    }
    pub fn add(&mut self, tracks: &[&Track]) {
        let ours = self.ours;
        let how = self.how;
        let near = if how == Compare::Exact {
            only_fit
        } else {
            listed_length
        };
        self.songs |= !tracks.is_empty();
        let any_size = matches!(how, Compare::Names | Compare::Loose | Compare::LooseOrTitle);
        if !any_size && tracks.len() > ours.len() * 2 {
            return;
        }
        let mut used = vec![false; tracks.len()];
        for ((title, length), found) in ours.iter().zip(&mut self.found) {
            let at = tracks.iter().enumerate().position(|(at, track)| {
                if how == Compare::Names {
                    return !used[at] && base(&track.title) == base(title);
                }
                // Stores and tags put the guests in different places. That is
                // the same song only when the length agrees too.
                let same = plain(&track.title) == plain(title);
                !used[at]
                    && (same || unguested(&track.title) == unguested(title))
                    && match track.duration_ms.filter(|ms| *ms > 0) {
                        Some(theirs) => length.is_some_and(|ours| near(ours, theirs)),
                        None if !same => false,
                        None => matches!(how, Compare::OrTitle | Compare::LooseOrTitle),
                    }
            });
            if let Some(at) = at {
                used[at] = true;
                *found = true;
            }
        }
        self.in_one = self.in_one.max(used.iter().filter(|used| **used).count());
    }
    pub fn finish(self, waiting: bool) -> Held {
        Held {
            together: self.found.iter().filter(|found| **found).count(),
            in_one: self.in_one,
            waiting,
            songs: self.songs,
        }
    }
}

fn coverage(candidate: &Candidate, ours: &[(String, Option<i64>)], how: Compare) -> Held {
    let mut check = Coverage::new(ours, how);
    for edition in candidate.editions.iter().take(12) {
        let store_only = edition.songs.iter().all(|t| t.store);
        let tracks: Vec<_> = edition
            .songs
            .iter()
            .filter(|t| !t.store || store_only)
            .collect();

        check.add(&tracks);
        if check.complete() {
            break;
        }
    }
    check.finish(candidate.pending)
}

/// How much evidence a missing shop ID or a shortened title needs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Proof {
    Half,
    All,
}
impl Proof {
    pub fn required(title: &str, tagged: bool, named: bool, gone: bool) -> Option<Self> {
        if tagged {
            return None;
        }
        if named {
            gone.then_some(Self::Half)
        } else {
            (gone || !untagged(title).is_empty()).then_some(Self::All)
        }
    }
    pub fn comparison(self) -> Compare {
        match self {
            Self::Half => Compare::Names,
            Self::All => Compare::Exact,
        }
    }
    pub fn accepts(self, count: usize, held: &Held) -> Option<bool> {
        if count == 0 {
            return Some(false);
        }
        let pass = match self {
            Self::Half => held.together * 2 >= count || !held.waiting && !held.songs,
            Self::All => held.together == count,
        };
        if pass {
            Some(true)
        } else {
            (!held.waiting).then_some(false)
        }
    }
}

pub fn comparison(count: usize, part: bool, store: bool) -> Compare {
    if count >= MANY {
        Compare::OrTitle
    } else if part {
        Compare::LooseOrTitle
    } else if store {
        Compare::Loose
    } else {
        Compare::Length
    }
}

/// Songs from which most of them are enough to tell an album. On a long
/// compilation some titles are always spelled in another way.
const MANY: usize = 8;

/// Albums read for one title at most. With more, none can be told apart.
pub const ALIKE: usize = 10;

fn titles(candidate: &Candidate) -> impl Iterator<Item = &str> {
    std::iter::once(candidate.title.as_str()).chain(candidate.aliases.iter().map(String::as_str))
}

fn release_id(record: &Candidate, value: &str) -> bool {
    record.id.to_string().eq_ignore_ascii_case(value)
        || record
            .ids
            .get("musicbrainz")
            .is_some_and(|id| id.eq_ignore_ascii_case(value))
}

fn edition_id(edition: &crate::Edition, value: &str) -> bool {
    edition.id.to_string().eq_ignore_ascii_case(value)
        || edition
            .ids
            .get("musicbrainz_release")
            .is_some_and(|id| id.eq_ignore_ascii_case(value))
}

fn has_id(record: &Candidate, key: &str, value: &str) -> bool {
    if key == "musicbrainz_release" {
        return !record.is_group
            && (release_id(record, value) || record.editions.iter().any(|e| edition_id(e, value)));
    }
    record
        .ids
        .get(key)
        .is_some_and(|id| id.eq_ignore_ascii_case(value))
        || (key == "musicbrainz"
            && record.is_group
            && record.id.to_string().eq_ignore_ascii_case(value))
}

pub fn store_title(name: &str, other: &str, apple: bool) -> bool {
    let local = fold(name);
    let other = fold(other);
    !local.is_empty()
        && (local == other
            || apple
                && [" - single", " - ep"]
                    .iter()
                    .any(|suffix| other.strip_suffix(suffix) == Some(&local)))
}

pub fn store_song(file: &File, record: &Recording) -> Result<(), &'static str> {
    let title_matches = std::iter::once(&record.title)
        .chain(&record.aliases)
        .any(|s| store_title(&file.title, s, false));

    let codes: BTreeSet<_> = file
        .isrc
        .split([',', ';', '/'])
        .chain(file.ids.get("isrc").into_iter().map(String::as_str))
        .filter_map(isrc)
        .collect();
    let same_code = record
        .ids
        .get("isrc")
        .filter(|s| !s.is_empty() && !codes.is_empty())
        .map(|s| {
            codes.len() == 1
                && s.split([',', ';'])
                    .filter_map(isrc)
                    .any(|code| codes.contains(&code))
        });
    song_check(
        title_matches,
        same_code,
        file.duration_ms,
        record.duration_ms,
    )
}

/// Check the duration and recording codes after an exact store lookup.
pub fn song_check(
    title_matches: bool,
    same_code: Option<bool>,
    local: Option<i64>,
    remote: Option<i64>,
) -> Result<(), &'static str> {
    let named = (!title_matches).then_some(reason::STORE_TITLE_DIFFERS);
    let slack = if title_matches && same_code == Some(true) {
        10_000
    } else {
        SAME_CUT_MS
    };
    if !local.zip(remote).is_some_and(|(local, remote)| {
        let slack = if title_matches {
            slack.max(local.unsigned_abs() / 10)
        } else {
            slack
        };
        remote > 0 && local.abs_diff(remote) <= slack
    }) {
        return Err(reason::STORE_LENGTH_DIFFERS);
    }
    match same_code {
        Some(true) => Ok(()),
        Some(false) => Err(reason::STORE_CODE_DIFFERS),
        None => named.map_or(Ok(()), Err),
    }
}

pub fn against_list(ours: &[(String, Option<i64>)], tracks: &[&Track]) -> bool {
    if tracks.is_empty() {
        return false;
    }
    // A short title inside a longer one is the same song with another note.
    // A shorter title is inside too many others to mean the same song.
    let inside = |a: &str, b: &str| a.chars().count() >= 6 && b.contains(a);
    let same = |a: &str, b: &str| a == b || inside(a, b) || inside(b, a);
    // Another mix of a song is still a song of this record, see `base`.
    // Titles in two scripts cannot be compared.
    let foreign = |name: &str| {
        name.chars().any(char::is_alphabetic)
            && !name.chars().any(|c| c.is_alphabetic() && c < '\u{250}')
    };
    !ours.is_empty()
        && ours.iter().all(|(name, length)| {
            let title = base(name);
            // A bonus track is often missing from the listed edition.
            !name.to_lowercase().contains("bonus")
                && tracks.iter().all(|track| {
                    !std::iter::once(&track.title)
                        .chain(track.aliases.iter())
                        .any(|other| foreign(other) != foreign(name) || same(&title, &base(other)))
                        && length
                            .zip(track.duration_ms)
                            .is_some_and(|(a, b)| !only_fit(a, b) && a.abs_diff(b) > 5_000)
                })
        })
}

/// An empty result and an incomplete list carry different evidence.
fn confirm(folder: &Folder, record: &Candidate, reason: &'static str) -> Answer {
    let title = album_name(folder);
    let ours = songs(folder);
    let named = titles(record).any(|name| plain(name) == plain(title));
    let tagged = album_ids(folder)
        .get("musicbrainz_release")
        .is_some_and(|id| has_id(record, "musicbrainz_release", id));
    if let Some(proof) = Proof::required(title, tagged, named, folder.id_gone) {
        let held = coverage(record, &ours, proof.comparison());
        if proof.accepts(ours.len(), &held) != Some(true) {
            return Answer::review(if held.waiting {
                reason::INCOMPLETE_LIST
            } else {
                reason::ALBUM_TRACKS_DIFFER
            });
        }
    }
    let tracks = record
        .editions
        .iter()
        .flat_map(|e| &e.songs)
        .collect::<Vec<_>>();
    if tracks.is_empty() && !ours.iter().any(|(_, ms)| ms.is_some_and(|n| n > 0)) {
        return Answer::review(reason::MISSING_LENGTHS_AND_LIST);
    }
    if !supported(folder, record) || against_list(&ours, &tracks) {
        return Answer::review(reason::ALBUM_TRACKS_DIFFER);
    }
    let mut answer = Answer::matched(record.id, reason);
    if record
        .editions
        .iter()
        .any(|e| release::on_release(&ours, &e.songs))
    {
        answer.reasons.push(reason::ON_RELEASE)
    }
    answer
}

fn songs(folder: &Folder) -> Vec<(String, Option<i64>)> {
    folder
        .files
        .iter()
        .map(|f| (f.title.clone(), f.duration_ms))
        .collect()
}

/// A different edition must not vouch for the one named in the files.
fn supported(folder: &Folder, record: &Candidate) -> bool {
    let ids = album_ids(folder);
    let fits =
        |edition: &crate::Edition| release::supports_identifier(&folder.files, &edition.songs);
    if !ids.is_empty() && ids.iter().all(|(key, value)| has_id(record, key, value)) {
        return record.editions.iter().any(|edition| {
            let named = match ids.get("musicbrainz_release") {
                Some(id) => {
                    edition_id(edition, id) || edition.id == record.id && release_id(record, id)
                }
                None => record.is_group || edition.id == record.id,
            };
            named && fits(edition)
        });
    }
    let Some(code) = barcode(&folder.files) else {
        return true;
    };
    // The title can lead to this record before the barcode lookup runs.
    let mut printed = record
        .editions
        .iter()
        .filter(|e| carries(e, &code))
        .peekable();
    printed.peek().is_none() || printed.any(fits)
}

fn carries(edition: &crate::Edition, code: &str) -> bool {
    edition
        .barcode
        .as_deref()
        .is_some_and(|b| same_code(code, b))
}

fn by_id(folder: &Folder, ids: &Ids, candidates: &[Candidate]) -> Answer {
    let mut found = candidates
        .iter()
        .filter(|c| ids.iter().all(|(k, v)| has_id(c, k, v)));
    let Some(one) = found.next() else {
        return Answer::review(reason::BINDING_CONFLICT);
    };
    if found.any(|other| other.id != one.id) {
        return Answer::review(reason::SEVERAL_IDS);
    }
    if ids.len() == 1 && (ids.contains_key("apple") || ids.contains_key("deezer")) {
        if !titles(one).any(|t| store_title(album_name(folder), t, ids.contains_key("apple"))) {
            return Answer::review(reason::STORE_TITLE_DIFFERS);
        }
        if ids.contains_key("deezer")
            && !one.artists.iter().any(|credit| {
                let name = fold(credit);
                !name.is_empty() && fold(album_artist(folder)).contains(&name)
            })
        {
            return Answer::review(reason::STORE_ARTIST_DIFFERS);
        }
    }
    confirm(folder, one, reason::IDENTIFIER)
}

fn by_title<'a>(folder: &Folder, candidates: &'a [Candidate]) -> Option<&'a Candidate> {
    let year = folder.year?;
    let groups: Vec<_> = candidates.iter().filter(|r| r.is_group).collect();
    let credits: Vec<_> = groups.iter().map(|r| r.artists.join(" & ")).collect();
    let titles: Vec<_> = groups
        .iter()
        .zip(&credits)
        .map(|(r, credit)| AlbumTitle {
            title: &r.title,
            year: r.year,
            artist: Some(credit),
            listed: r.editions.iter().any(|e| !e.songs.is_empty()),
            pending: r.pending,
        })
        .collect();
    let measured = folder
        .files
        .iter()
        .any(|file| file.duration_ms.is_some_and(|ms| ms > 0));
    let index = title_pick(
        album_name(folder),
        year,
        album_artist(folder),
        &titles,
        TitleEvidence::Files { measured },
    )?;
    Some(groups[index])
}

pub fn winner(fitting: &mut [(usize, Uuid)], count: usize) -> Option<Uuid> {
    fitting.sort_by_key(|(songs, _)| std::cmp::Reverse(*songs));
    let next = fitting.get(1).map_or(0, |(songs, _)| *songs);
    match fitting.first() {
        Some((all, album)) if *all == count && next < count => Some(*album),
        Some((most, album)) if count >= MANY && *most * 3 >= count * 2 && next * 2 < *most => {
            Some(*album)
        }
        _ => None,
    }
}

pub fn album(folder: &Folder, candidates: &[Candidate]) -> Answer {
    if folder.files.is_empty() {
        return Answer::none(reason::NO_FILES);
    }
    if folder
        .files
        .iter()
        .all(|f| f.duration_ms.is_none_or(|ms| ms <= 0))
        && candidates
            .iter()
            .all(|c| c.editions.iter().all(|e| e.songs.is_empty()))
    {
        return Answer::review(reason::MISSING_LENGTHS_AND_LIST);
    }
    if let Some(id) = folder.current {
        let Some(record) = candidates.iter().find(|r| r.id == id) else {
            return Answer::review(reason::CURRENT_MISSING);
        };
        if record.pending {
            return Answer::review(reason::INCOMPLETE_LIST);
        }
        if record.editions.iter().all(|e| e.songs.is_empty())
            && folder
                .files
                .iter()
                .all(|f| f.duration_ms.is_none_or(|ms| ms <= 0))
        {
            return Answer::review(reason::MISSING_LENGTHS_AND_LIST);
        }
        if !folder.manual && !supported(folder, record) {
            return Answer::review(reason::ALBUM_TRACKS_DIFFER);
        }
        return Answer::matched(
            id,
            if folder.manual {
                reason::MANUAL
            } else {
                reason::CURRENT
            },
        );
    }
    if candidates.is_empty() {
        return Answer::none(reason::NO_CANDIDATES);
    }
    if candidates.iter().any(|c| c.pending) {
        return Answer::review(reason::INCOMPLETE_LIST);
    }
    let ids = album_ids(folder);
    if !ids.is_empty() {
        return by_id(folder, &ids, candidates);
    }
    if let Some(one) = by_title(folder, candidates) {
        return confirm(folder, one, reason::SAME_TITLE);
    }
    let title = album_name(folder);
    let artist = album_artist(folder);
    let ours = songs(folder);
    let mut alike = BTreeMap::new();
    for reading in album_readings(title, artist) {
        for hit in candidates {
            let store = !hit.is_group && !hit.ids.contains_key("musicbrainz");
            if (hit.is_group || store)
                && album_credit(
                    artist,
                    reading,
                    &hit.title,
                    Some(&hit.artists.join(" & ")),
                    store,
                )
            {
                alike.insert(hit.id, (hit, store));
            }
        }
    }
    if !alike.is_empty() && alike.len() <= ALIKE && ours.iter().all(|(_, ms)| ms.is_some()) {
        let part = ours.iter().any(|(song, _)| base(song) != base(title));
        let mut fitting = Vec::new();
        for (&id, &(record, store)) in &alike {
            let how = comparison(ours.len(), part, store);
            let held = coverage(record, &ours, how);
            fitting.push((held.in_one, id));
        }
        if let Some(id) = winner(&mut fitting, ours.len()) {
            let record = alike[&id].0;
            let mut answer = confirm(folder, record, reason::ALBUM_TRACKS);
            if let Some(number) = store_clue(&folder.files, true)
                && record.ids.get("deezer") == Some(&number.to_string())
            {
                answer.reasons.push(reason::STORE_CLUE);
            }
            return answer;
        }
    }
    if let Some(id) = release::by_barcode(folder, candidates) {
        return Answer::matched(id, reason::BARCODE);
    }
    if let Some(code) = barcode(&folder.files)
        && candidates
            .iter()
            .flat_map(|record| &record.editions)
            .any(|edition| carries(edition, &code))
    {
        return Answer::review(reason::ALBUM_TRACKS_DIFFER);
    }
    if alike.is_empty() {
        Answer::none(reason::NO_CANDIDATE_FITS)
    } else if ours.iter().any(|(_, ms)| ms.is_none()) {
        Answer::review(
            if alike
                .values()
                .all(|(r, _)| r.editions.iter().all(|e| e.songs.is_empty()))
            {
                reason::MISSING_LENGTHS_AND_LIST
            } else {
                reason::MISSING_LENGTH
            },
        )
    } else {
        Answer::review(reason::ALBUM_NOT_UNIQUE)
    }
}

pub fn song_credit(
    title: &str,
    guests: &[String],
    artist: &str,
    other: &str,
    credit: &str,
) -> bool {
    let first = artist
        .split([',', ';', '&'])
        .next()
        .unwrap_or(artist)
        .trim();
    let theirs = bare_song(other).map_or_else(|| other.to_owned(), |(bare, _)| bare);
    let named = fold(&format!("{credit} {other}"));
    same_name("recording", &theirs, title)
        && (leads(artist, credit) || leads(first, credit))
        && guests.iter().all(|guest| named.contains(&fold(guest)))
}

pub fn album_credit(
    artist: &str,
    reading: &str,
    title: &str,
    credit: Option<&str>,
    store: bool,
) -> bool {
    (same_name("release_group", title, reading) || same_volume(title, reading))
        && credit.map_or(store, |c| leads(artist, c))
}

/// A song without guest or original mix notes must still have a unique length and credit.
pub fn without_notes(file: &File) -> Option<Uuid> {
    let (title, guests) = bare_song(&file.title)?;
    let artist = file.artists.join(" & ");

    let length = file.duration_ms?;
    if file.candidates.len() >= 50 {
        return None;
    }
    let mut alike = BTreeMap::new();
    for hit in &file.candidates {
        if song_credit(
            &title,
            &guests,
            &artist,
            &hit.title,
            &hit.artists.join(" & "),
        ) {
            alike.insert(hit.id, hit);
        }
    }
    if alike.len() > ALIKE {
        return None;
    }
    let mut found = alike.values().filter(|r| {
        r.duration_ms
            .is_some_and(|ms| ms > 0 && length.abs_diff(ms) <= SAME_CUT_MS)
    });
    let first = found.next()?;
    found.next().is_none().then_some(first.id)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn one_album_must_stand_out() {
        let a = Uuid::from_u128(1);
        let b = Uuid::from_u128(2);
        for (ours, first, second, expected) in [
            (1, 1, 1, None),
            (1, 1, 0, Some(a)),
            (7, 6, 0, None),
            (8, 6, 2, Some(a)),
            (8, 6, 3, None),
            (9, 6, 2, Some(a)),
            (9, 9, 8, Some(a)),
            (10, 6, 0, None),
        ] {
            assert_eq!(winner(&mut [(second, b), (first, a)], ours), expected);
        }
    }
}
#[cfg(test)]
mod albums {
    use super::*;
    use crate::{Edition, Outcome};
    fn folder() -> Folder {
        Folder {
            title: "Gale Ink".into(),
            album_artist: "Tilo".into(),
            files: vec![File {
                title: "Moth Vale".into(),
                duration_ms: Some(102_000),
                ..Default::default()
            }],
            ..Default::default()
        }
    }
    fn store() -> Candidate {
        Candidate {
            id: Uuid::from_u128(2),
            title: "Gale Ink".into(),
            artists: vec!["Tilo".into()],
            editions: vec![Edition {
                id: Uuid::from_u128(2),
                songs: ["Moth Vale", "Blue Hand", "Journeyman Coil"]
                    .map(|title| Track {
                        title: title.into(),
                        duration_ms: Some(101_000),
                        store: true,
                        ..Default::default()
                    })
                    .to_vec(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }
    #[test]
    fn shop_album_with_one_file_of_three() {
        let f = folder();
        let c = store();
        assert_eq!(
            album(&f, std::slice::from_ref(&c)).outcome,
            Outcome::Match(c.id)
        );
        let other = Candidate {
            id: Uuid::from_u128(3),
            is_group: true,
            ..c.clone()
        };
        assert_eq!(album(&f, &[c, other]).outcome, Outcome::Review);
    }
    #[test]
    fn a_missing_list_is_not_a_length() {
        let mut f = folder();
        f.year = Some(2022);
        f.files[0].duration_ms = None;
        let c = Candidate {
            year: f.year,
            is_group: true,
            editions: vec![],
            ..store()
        };
        let result = album(&f, &[c]);
        assert_eq!(result, Answer::review("missing_lengths_and_list"));
    }
    #[test]
    fn no_binding_while_the_competing_record_is_unread() {
        let c = store();
        let other = Candidate {
            id: Uuid::from_u128(3),
            pending: true,
            ..c.clone()
        };
        assert_eq!(
            album(&folder(), &[c, other]),
            Answer::review("incomplete_list")
        );
    }
    #[test]
    fn several_codes_do_not_verify_a_translation() {
        let mut f = File {
            title: "Vapor Turn".into(),
            isrc: "XYABC1212345".into(),
            duration_ms: Some(100_000),
            ..Default::default()
        };
        let r = Recording {
            title: "Spare Ash".into(),
            ids: Ids::from([("isrc".into(), f.isrc.clone())]),
            duration_ms: f.duration_ms,
            ..Default::default()
        };
        assert_eq!(store_song(&f, &r), Ok(()));
        f.isrc.push_str(";XYABC1276543");
        assert_eq!(store_song(&f, &r), Err("store_code_differs"));
    }
}
