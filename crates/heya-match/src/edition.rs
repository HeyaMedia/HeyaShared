//! Choose an edition by its songs and the facts in the files.
use crate::{
    Candidate, Edition as ReleaseEdition, EditionChoice, File as Song, Folder, release::same_title,
    versions::listed_length,
};
use std::{cmp::Reverse, collections::HashSet};
use uuid::Uuid;
/// How well one edition is the files.
#[derive(Clone, Copy, Default)]
pub struct Score {
    /// Our songs on it at their length.
    pub fitting: usize,
    /// How far its number of songs is from ours.
    pub apart: usize,
    /// Songs on the same disc and position.
    pub placed: usize,
    /// Sum of the length differences in milliseconds.
    pub off: i64,
}

impl Score {
    fn rank(&self) -> (Reverse<usize>, usize, Reverse<usize>, i64) {
        (
            Reverse(self.fitting),
            self.apart,
            Reverse(self.placed),
            self.off,
        )
    }
}

/// Pair our songs with those of an edition, each used once, the closest first.
fn score(ours: &[Song], edition: &ReleaseEdition) -> Score {
    let mut pairs = Vec::new();
    for (i, song) in ours.iter().enumerate() {
        let Some(length) = song.duration_ms else {
            continue;
        };
        for (j, theirs) in edition.songs.iter().enumerate() {
            let Some(other) = theirs.duration_ms else {
                continue;
            };
            if listed_length(length, other) && same_title(&song.title, &theirs.title) {
                let placed = song.number == theirs.position
                    && song.disc.unwrap_or(1) == theirs.disc.unwrap_or(1);
                pairs.push((!placed, (length - other).abs(), i, j));
            }
        }
    }
    pairs.sort_unstable();
    let (mut mine, mut used) = (HashSet::new(), HashSet::new());
    let mut score = Score::default();
    for (unplaced, off, i, j) in pairs {
        if !mine.contains(&i) && !used.contains(&j) {
            mine.insert(i);
            used.insert(j);
            score.fitting += 1;
            score.placed += usize::from(!unplaced);
            score.off += off;
        }
    }
    score.apart = edition.songs.len().abs_diff(ours.len());
    score
}

/// What the files' tags say of their edition.
pub struct Tags(pub Vec<(String, String)>);

impl Tags {
    fn any(&self, keys: &[&str], value: Option<&str>) -> bool {
        value.is_some_and(|value| {
            self.0
                .iter()
                .any(|(k, v)| keys.contains(&k.as_str()) && v.trim().eq_ignore_ascii_case(value))
        })
    }

    /// How many facts of the edition the tags repeat.
    fn backing(&self, edition: &ReleaseEdition) -> usize {
        let id = edition.id.to_string();
        let year = edition.date.as_deref().and_then(|d| d.get(..4));
        [
            self.any(&["musicbrainz_release"], Some(&id)),
            self.any(&["probe_music_tag_barcode"], edition.barcode.as_deref()),
            self.any(
                &["probe_music_tag_catalognumber"],
                edition.catalog_number.as_deref(),
            ),
            self.any(&["probe_music_tag_label"], edition.label.as_deref()),
            self.any(
                &["probe_music_tag_releasecountry"],
                edition.country.as_deref(),
            ),
            year.is_some_and(|year| {
                self.0
                    .iter()
                    .any(|(k, v)| k.ends_with("_date") && v.get(..4) == Some(year))
            }),
            self.any(&["probe_music_tag_media"], edition.media.as_deref()),
        ]
        .into_iter()
        .filter(|backed| *backed)
        .count()
    }
}

/// Words by which a title says that it is another edition than the plain one.
const EDITIONS: [&str; 5] = ["deluxe", "anniversary", "expanded", "remaster", "live"];

fn edition_words(title: &str) -> Vec<&'static str> {
    let words: Vec<_> = title
        .split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .collect();
    EDITIONS
        .into_iter()
        .filter(|edition| {
            words
                .iter()
                .any(|w| w == edition || (*edition == "remaster" && w.starts_with("remaster")))
        })
        .collect()
}

fn folded(title: &str) -> String {
    title
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Tags {
    /// How much the files say that they are this edition: its ID or barcode,
    /// or its name in their album title.
    pub fn naming(&self, edition: &ReleaseEdition) -> i32 {
        let albums: Vec<&str> = self
            .0
            .iter()
            .filter(|(k, _)| k.ends_with("_tag_album"))
            .map(|(_, v)| v.as_str())
            .collect();
        let said: HashSet<_> = albums.iter().flat_map(|a| edition_words(a)).collect();
        let theirs = edition_words(&edition.title);
        let shared = theirs.iter().filter(|w| said.contains(*w)).count();
        let exact = albums.iter().any(|a| folded(a) == folded(&edition.title));
        let id = edition.id.to_string();
        let identified = self.any(&["musicbrainz_release"], Some(&id))
            || self.any(&["probe_music_tag_barcode"], edition.barcode.as_deref());
        i32::from(identified) * 10 + i32::from(exact) * 2 + shared as i32 * 2
            - (theirs.len() - shared) as i32
    }
}

impl Tags {
    /// Whether the files' album title has a word that the first title has and
    /// the second lacks.
    fn loses(&self, has: &str, lacks: &str) -> bool {
        let words = |title: &str| -> HashSet<String> {
            title
                .split(|c: char| !c.is_alphanumeric())
                .filter(|word| !word.is_empty())
                .map(str::to_lowercase)
                .collect()
        };
        let (has, lacks) = (words(has), words(lacks));
        self.0
            .iter()
            .filter(|(k, _)| k.ends_with("_tag_album"))
            .flat_map(|(_, v)| words(v))
            .any(|word| has.contains(&word) && !lacks.contains(&word))
    }
}

/// Whether an album stays on the release that it is bound to, rather than take
/// another one that the files fit. It changes only for more of our songs or
/// for what the files name.
pub fn stays(
    tags: &Tags,
    ours: usize,
    (bound, held): (&ReleaseEdition, Score),
    (other, fit): (&ReleaseEdition, Score),
) -> bool {
    // Without any length, how many songs fit it is not known.
    bound.songs.iter().all(|s| s.duration_ms.is_none())
        || tags.loses(&bound.title, &other.title)
        || (other.songs.len() < ours && bound.songs.len() >= ours)
        || (fit.fitting <= held.fitting && tags.naming(other) <= tags.naming(bound))
}

fn state(fitting: usize, ours: usize) -> &'static str {
    if fitting == ours {
        "all"
    } else if fitting >= 3 && fitting * 5 >= ours * 4 {
        "most"
    } else if fitting * 2 < ours {
        "none_fits"
    } else {
        "some"
    }
}

/// The result for one album.
struct Verdict<'a> {
    state: &'static str,
    best: Option<(&'a ReleaseEdition, Score)>,
    tied: bool,
}

/// Choose among the editions. `present` is the one that is bound or was chosen
/// before, `tagged` the release that the tags name.
fn judge<'a>(
    ours: &[Song],
    editions: &'a [ReleaseEdition],
    present: Option<Uuid>,
    tagged: Option<Uuid>,
    tags: &Tags,
) -> Verdict<'a> {
    let mut ranked: Vec<_> = editions
        .iter()
        .filter(|e| e.songs.iter().any(|s| s.duration_ms.is_some()))
        .map(|e| (e, score(ours, e)))
        .collect();
    if ranked.is_empty() {
        return Verdict {
            state: "unjudged",
            best: None,
            tied: false,
        };
    }
    ranked.sort_by_cached_key(|(e, s)| {
        (
            Reverse(s.fitting),
            Reverse(tags.naming(e)),
            s.rank(),
            Reverse(tags.backing(e)),
            Some(e.id) != present,
            e.status.as_deref() != Some("Official"),
            e.date.clone().unwrap_or_else(|| "9999".into()),
            e.id,
        )
    });
    let (top, best) = (ranked[0].0, ranked[0].1);
    let tied = ranked
        .get(1)
        .is_some_and(|(e, s)| s.rank() == best.rank() && tags.backing(e) == tags.backing(top));
    // The edition that the tags name stays when it holds all our songs.
    let chosen = ranked
        .iter()
        .find(|(e, s)| Some(e.id) == tagged && s.fitting == ours.len())
        .copied()
        .unwrap_or((top, best));
    Verdict {
        state: state(chosen.1.fitting, ours.len()),
        best: Some(chosen),
        tied,
    }
}

fn tags(folder: &Folder) -> Tags {
    let mut tags = Vec::new();
    for file in &folder.files {
        let t = &file.tags;
        for (key, value) in [
            ("album", &t.album),
            ("barcode", &t.barcode),
            ("catalognumber", &t.catalog_number),
            ("label", &t.label),
            ("releasecountry", &t.country),
            ("date", &t.date),
            ("media", &t.media),
        ] {
            if !value.is_empty() {
                tags.push((format!("probe_music_tag_{key}"), value.clone()));
            }
        }
        if let Some(id) = file.ids.get("musicbrainz_release") {
            tags.push(("musicbrainz_release".into(), id.clone()));
        }
    }
    if let Some(id) = folder.ids.get("musicbrainz_release") {
        tags.push(("musicbrainz_release".into(), id.clone()));
    }
    Tags(tags)
}

pub fn choose(folder: &Folder, record: &Candidate) -> EditionChoice {
    let tags = tags(folder);
    let tagged = tags
        .0
        .iter()
        .filter(|(k, _)| k == "musicbrainz_release")
        .find_map(|(_, v)| {
            Uuid::parse_str(v.trim())
                .ok()
                .filter(|id| (1..=8).contains(&id.get_version_num()))
        });
    select(&folder.files, record, tagged, &tags)
}

/// Choose from the supplied edition lists using the original tag values.
pub fn select(
    ours: &[Song],
    record: &Candidate,
    tagged: Option<Uuid>,
    tags: &Tags,
) -> EditionChoice {
    let group = record.is_group;
    let bound = record.id;

    let present = if group { tagged } else { Some(bound) };
    let mut verdict = judge(ours, &record.editions, present, tagged, tags);
    let current = record.editions.iter().find(|e| e.id == bound);
    if let (Some(best), Some(current), false) = (verdict.best, current, group)
        && matches!(verdict.state, "all" | "most")
        && best.0.id != bound
    {
        let held = score(ours, current);
        if stays(tags, ours.len(), (current, held), best) {
            verdict.best = Some((current, held));
            verdict.state = state(held.fitting, ours.len());
        }
    }

    EditionChoice {
        id: verdict.best.map(|(edition, _)| edition.id),
        fit: verdict.state,
        fitting: verdict.best.map_or(0, |(_, score)| score.fitting),
        tied: verdict.tied,
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_album_title_in_the_files_names_their_edition() {
        let tags = |album: &str| Tags(vec![("probe_music_tag_album".to_owned(), album.to_owned())]);
        let edition = |title: &str| ReleaseEdition {
            title: title.to_owned(),
            ..Default::default()
        };
        let (plain, deluxe) = (edition("Fog Lane"), edition("Fog Lane (deluxe edition)"));
        let files = tags("Fog Lane (Deluxe Edition) [2012 Remaster]");
        assert!(files.naming(&deluxe) > files.naming(&plain));
        let files = tags("Fog Lane");
        assert!(files.naming(&plain) > files.naming(&deluxe));
    }

    #[test]
    fn a_release_is_not_left_for_a_lesser_one() {
        let release = |title: &str, songs: usize| ReleaseEdition {
            title: title.to_owned(),
            songs: (0..songs)
                .map(|_| crate::Track {
                    duration_ms: Some(200_000),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let fit = |fitting| Score {
            fitting,
            ..Score::default()
        };
        let tags = Tags(vec![(
            "probe_music_tag_album".to_owned(),
            "Bluff Shell (Charity Edition)".to_owned(),
        )]);
        let bound = release("Bluff Shell (charity)", 11);
        let stays = |other: &ReleaseEdition| stays(&tags, 11, (&bound, fit(8)), (other, fit(10)));
        assert!(!stays(&release("Bluff Shell charity reissue", 11)));
        // The files name what only the bound one has.
        assert!(stays(&release("Bluff Shell", 11)));
        // Fewer songs than there are files.
        assert!(stays(&release("Bluff Shell (charity)", 10)));
    }
}

#[cfg(test)]
mod ranking {
    use super::*;
    #[test]
    fn positions_then_lengths_break_a_tie() {
        let song = Song {
            title: "Blue Larch".into(),
            duration_ms: Some(100_000),
            number: Some(2),
            ..Default::default()
        };
        let release = |id, place, ms| ReleaseEdition {
            id: Uuid::from_u128(id),
            songs: vec![crate::Track {
                title: song.title.clone(),
                position: Some(place),
                disc: Some(1),
                duration_ms: Some(ms),
                ..Default::default()
            }],
            ..Default::default()
        };
        for (pos, ms, id, tied) in [
            (1, 100_000, 2, false),
            (2, 100_500, 1, false),
            (2, 101_000, 1, true),
            (2, 103_000, 2, false),
        ] {
            let editions = [release(1, pos, ms), release(2, 2, 101_000)];
            let result = judge(
                std::slice::from_ref(&song),
                &editions,
                None,
                None,
                &Tags(vec![]),
            );
            assert_eq!(
                (result.best.unwrap().0.id, result.state, result.tied),
                (Uuid::from_u128(id), "all", tied)
            );
        }
    }
}
