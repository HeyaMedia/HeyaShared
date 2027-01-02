//! Inputs and results for a folder of songs.
use std::collections::BTreeMap;
use uuid::Uuid;

/// Provider names mapped to their identifiers. Record IDs are separate.
pub type Ids = BTreeMap<String, String>;

/// The local album and its files. The caller supplies file names without directories.
#[derive(Clone, Debug, Default)]
pub struct Folder {
    pub name: String,
    pub title: String,
    pub album_artist: String,
    pub year: Option<i32>,
    pub ids: Ids,
    pub files: Vec<File>,
    /// The existing catalog match, if any.
    pub current: Option<Uuid>,
    /// The provider no longer knows the tagged ID.
    pub id_gone: bool,
    /// Keep a choice made by hand.
    pub manual: bool,
}

/// Tags that can distinguish editions even when the songs are identical.
#[derive(Clone, Debug, Default)]
pub struct Tags {
    pub album: String,
    pub barcode: String,
    pub catalog_number: String,
    pub label: String,
    pub country: String,
    pub date: String,
    pub media: String,
}

#[derive(Clone, Debug, Default)]
pub struct File {
    pub title: String,
    pub artists: Vec<String>,
    pub album_artist: String,
    pub disc: Option<i32>,
    pub number: Option<i32>,
    pub duration_ms: Option<i64>,
    pub ids: Ids,
    pub isrc: String,
    pub tags: Tags,
    /// File name without its extension.
    pub stem: String,
    pub explicit: Option<bool>,
    pub current: Option<Recording>,
    /// A specific alternative to check against the current recording.
    pub proposed: Option<Uuid>,
    /// The provider has withdrawn the tagged recording.
    pub id_gone: bool,
    pub manual: bool,
    pub rejected: Vec<Uuid>,
    /// Results of a search for this song.
    pub candidates: Vec<Recording>,
    /// Other recordings of this song by the same artist.
    pub versions: Vec<Recording>,
    /// Other files share the current recording.
    pub shared: bool,
    /// Scores have already been calculated by the caller.
    pub fingerprints: Vec<Fingerprint>,
}

#[derive(Clone, Debug, Default)]
pub struct Candidate {
    pub id: Uuid,
    pub ids: Ids,
    pub title: String,
    pub aliases: Vec<String>,
    pub artists: Vec<String>,
    pub year: Option<i32>,
    pub release_type: String,
    /// A release group can contain several editions. A shop release can stand alone.
    pub is_group: bool,
    pub group: Option<Uuid>,
    pub editions: Vec<Edition>,
    /// The caller still awaits a record or its tracks.
    pub pending: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Edition {
    pub id: Uuid,
    pub ids: Ids,
    pub title: String,
    pub barcode: Option<String>,
    pub catalog_number: Option<String>,
    pub label: Option<String>,
    pub country: Option<String>,
    pub date: Option<String>,
    pub media: Option<String>,
    pub status: Option<String>,
    pub songs: Vec<Track>,
}

#[derive(Clone, Debug, Default)]
pub struct Track {
    /// A list can give a title and length before a recording has an ID.
    pub id: Option<Uuid>,
    pub title: String,
    pub aliases: Vec<String>,
    pub duration_ms: Option<i64>,
    pub disc: Option<i32>,
    pub position: Option<i32>,
    pub ids: Ids,
    pub note: String,
    /// A shop copy listed alongside the catalog track.
    pub store: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Recording {
    pub id: Uuid,
    pub ids: Ids,
    pub title: String,
    pub aliases: Vec<String>,
    pub artists: Vec<String>,
    pub albums: Vec<String>,
    pub duration_ms: Option<i64>,
    pub note: String,
    /// Former recording IDs that now refer to this record.
    pub merged: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Fingerprint {
    pub recording: Recording,
    pub score: f64,
    pub release_groups: Vec<(Uuid, String)>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Match(Uuid),
    Review,
    Nothing,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Answer {
    pub outcome: Outcome,
    pub reasons: Vec<&'static str>,
}

impl Answer {
    pub(crate) fn new(outcome: Outcome, reason: &'static str) -> Self {
        debug_assert!(crate::ALL_REASONS.contains(&reason));
        Self {
            outcome,
            reasons: vec![reason],
        }
    }
    pub(crate) fn matched(id: Uuid, reason: &'static str) -> Self {
        Self::new(Outcome::Match(id), reason)
    }
    pub(crate) fn review(reason: &'static str) -> Self {
        Self::new(Outcome::Review, reason)
    }
    pub(crate) fn none(reason: &'static str) -> Self {
        Self::new(Outcome::Nothing, reason)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EditionChoice {
    pub id: Option<Uuid>,
    pub fit: &'static str,
    pub fitting: usize,
    pub tied: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Decision {
    pub rules_version: u32,
    pub album: Answer,
    pub edition: EditionChoice,
    /// One answer for each file, in input order.
    pub songs: Vec<Answer>,
}
