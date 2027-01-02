//! Cases shared by the folder, release, version and recording rules.
use heya_match::{
    Answer, Candidate, Edition, File, Fingerprint, Folder, Ids, Outcome, Recording, Track,
    match_folder,
};
use uuid::Uuid;
const GROUP: Uuid = Uuid::from_u128(101);
const RELEASE: Uuid = Uuid::from_u128(102);
const FIRST: Uuid = Uuid::from_u128(201);
const SECOND: Uuid = Uuid::from_u128(202);
fn fixture() -> (Folder, Candidate) {
    let mut folder = Folder {
        title: "Fog Brick".into(),
        album_artist: "Tilo Amber".into(),
        year: Some(2042),
        ..Default::default()
    };
    let mut edition = Edition {
        id: RELEASE,
        title: folder.title.clone(),
        ..Default::default()
    };
    for (index, (id, name, length)) in [
        (FIRST, "Lime Feather", 110_000),
        (SECOND, "River Nail", 190_000),
    ]
    .into_iter()
    .enumerate()
    {
        let number = Some(index as i32 + 1);
        folder.files.push(File {
            title: name.into(),
            number,
            artists: vec![folder.album_artist.clone()],
            duration_ms: Some(length),
            ..Default::default()
        });
        edition.songs.push(Track {
            id: Some(id),
            title: name.into(),
            duration_ms: Some(length),
            disc: Some(1),
            position: number,
            ..Default::default()
        });
    }
    let record = Candidate {
        id: GROUP,
        is_group: true,
        title: folder.title.clone(),
        artists: vec![folder.album_artist.clone()],
        year: folder.year,
        editions: vec![edition],
        ..Default::default()
    };
    (folder, record)
}
fn result(answer: &Answer) -> (Outcome, &'static str) {
    (answer.outcome, answer.reasons[0])
}

#[test]
fn the_folder_cases() {
    use Outcome::*;
    let (folder, group) = fixture();
    for (case, expected, fit, first) in [
        ("full", (Match(GROUP), "same_title"), "all", Match(FIRST)),
        (
            "shop",
            (Match(RELEASE), "album_tracks"),
            "all",
            Match(FIRST),
        ),
        (
            "shop_id",
            (Match(RELEASE), "identifier"),
            "all",
            Match(FIRST),
        ),
        (
            "partial",
            (Match(GROUP), "album_tracks"),
            "all",
            Match(FIRST),
        ),
        ("disc", (Match(GROUP), "same_title"), "all", Match(FIRST)),
        ("various", (Match(GROUP), "same_title"), "all", Match(FIRST)),
        ("barcode", (Match(RELEASE), "barcode"), "all", Match(FIRST)),
        ("tie", (Review, "album_not_unique"), "unjudged", Review),
        (
            "missing",
            (Review, "missing_lengths_and_list"),
            "unjudged",
            Review,
        ),
        ("pending", (Review, "incomplete_list"), "unjudged", Review),
        (
            "unknown",
            (Nothing, "no_candidate_fits"),
            "unjudged",
            Nothing,
        ),
        ("isrc", (Match(GROUP), "same_title"), "all", Review),
        ("refused", (Match(GROUP), "same_title"), "all", Review),
        (
            "lengthless",
            (Match(GROUP), "same_title"),
            "unjudged",
            Match(FIRST),
        ),
        (
            "different",
            (Review, "album_tracks_differ"),
            "unjudged",
            Review,
        ),
    ] {
        let mut files = folder.clone();
        let mut record = group.clone();
        let mut candidates = Vec::new();
        match case {
            "shop" | "shop_id" | "barcode" => {
                record.id = RELEASE;
                record.is_group = false;
                for song in &mut record.editions[0].songs {
                    song.store = true;
                }
                if case == "shop_id" {
                    files.ids.insert("deezer".into(), "352".into());
                    record.ids = files.ids.clone();
                }
                if case == "barcode" {
                    record.title = "Violet Nail".into();
                    files.files[0].tags.barcode = "12345670".into();
                    record.editions[0].barcode = Some("12345670".into());
                }
            }
            "partial" => {
                files.year = None;
                files.files.pop();
            }
            "disc" => {
                files.name = "Fog Brick/CD-02".into();
                files.title.clear();
            }
            "various" => {
                files.album_artist = "VA".into();
                record.artists = vec!["Various Artists".into()];
            }
            "tie" => candidates.push(Candidate {
                id: Uuid::from_u128(103),
                ..group.clone()
            }),
            "missing" => {
                record.editions.clear();
                for f in &mut files.files {
                    f.duration_ms = None;
                }
            }
            "pending" => record.pending = true,
            "unknown" => record.artists = vec!["Nolo".into()],
            "isrc" => {
                files.files[0].isrc = "XYABC1534567".into();
                record.editions[0].songs[0]
                    .ids
                    .insert("isrc".into(), "XYABC1587654".into());
            }
            "refused" => files.files[0].rejected.push(FIRST),
            "lengthless" => {
                for s in &mut record.editions[0].songs {
                    s.duration_ms = None;
                }
            }
            "different" => {
                for s in &mut record.editions[0].songs {
                    s.title = "Mist Parcel".into();
                    s.duration_ms = Some(300_000);
                }
            }
            _ => {}
        }
        candidates.push(record);
        let decision = match_folder(&files, &candidates);
        assert_eq!(decision.rules_version, 2);
        for answer in std::iter::once(&decision.album).chain(&decision.songs) {
            assert!(
                answer
                    .reasons
                    .iter()
                    .all(|code| heya_match::ALL_REASONS.contains(code))
            );
        }
        assert_eq!(result(&decision.album), expected, "{case}");
        assert_eq!(decision.edition.fit, fit, "{case}");
        assert_eq!(
            decision.edition.id,
            (fit == "all").then_some(RELEASE),
            "{case}"
        );
        assert_eq!(decision.songs.len(), files.files.len(), "{case}");
        assert_eq!(decision.songs[0].outcome, first, "{case}");
        if decision.songs.len() == 2 && matches!(expected.0, Match(_)) {
            assert_eq!(decision.songs[1].outcome, Match(SECOND), "{case}");
        }
    }
}

#[test]
fn fingerprint_decisions_use_the_score_and_the_whole_title() {
    let (mut folder, _) = fixture();
    folder.files.truncate(1);
    for (score, delta, name, expected) in [
        (0.9, 3_000, "Lime Feather", Outcome::Match(FIRST)),
        (0.9, 3_001, "Lime Feather", Outcome::Nothing),
        (0.899, 0, "Lime Feather", Outcome::Nothing),
        (0.99, 0, "Lime Feather (Live)", Outcome::Review),
        (0.99, 0, "Lime Feather (Remix)", Outcome::Review),
        (0.99, 0, "Lime Feather (Radio Edit)", Outcome::Review),
    ] {
        let recording = Recording {
            id: FIRST,
            title: name.into(),
            duration_ms: Some(110_000 + delta),
            artists: vec![folder.album_artist.clone()],
            ..Default::default()
        };
        folder.files[0].fingerprints = vec![Fingerprint {
            recording,
            score,
            ..Default::default()
        }];
        let answer = match_folder(&folder, &[]);
        assert_eq!(answer.songs[0].outcome, expected, "{name} {score} {delta}");
    }
}

#[test]
fn tags_preserve_manual_choices_and_refuse_the_wrong_record() {
    let (mut folder, record) = fixture();
    let id = Uuid::from_u128(0x00000000_0000_4000_8000_000000000001);
    let ids = Ids::from([("musicbrainz".into(), id.to_string())]);
    let wrong = Recording {
        id: SECOND,
        title: "River Nail".into(),
        duration_ms: Some(190_000),
        ids: ids.clone(),
        ..Default::default()
    };
    folder.files[0].ids = ids;
    folder.files[0].candidates.push(wrong.clone());
    assert_eq!(
        result(&match_folder(&folder, std::slice::from_ref(&record)).songs[0]),
        (Outcome::Review, "tagged_id_contradicts")
    );
    folder.files[0].current = Some(wrong);
    folder.files[0].manual = true;
    assert_eq!(
        result(&match_folder(&folder, &[record]).songs[0]),
        (Outcome::Match(SECOND), "manual")
    );
}

#[test]
fn a_live_recording_stays_on_its_live_album() {
    let (mut folder, record) = fixture();
    let song = &mut folder.files[0];
    song.current = Some(Recording {
        id: Uuid::from_u128(333),
        title: song.title.clone(),
        duration_ms: Some(180_000),
        note: "live".into(),
        ..Default::default()
    });
    let decision = match_folder(&folder, std::slice::from_ref(&record));
    assert_eq!(
        result(&decision.songs[0]),
        (Outcome::Match(FIRST), "version_place")
    );
    folder.title.push_str(" (Live)");
    let live = Candidate {
        title: folder.title.clone(),
        ..record
    };
    assert_eq!(
        result(&match_folder(&folder, &[live]).songs[0]),
        (Outcome::Match(Uuid::from_u128(333)), "version_differs")
    );
}

#[test]
fn the_chosen_edition_decides_between_otherwise_identical_songs() {
    let (mut folder, mut record) = fixture();
    let mut other = record.editions[0].clone();
    other.id = Uuid::from_u128(103);
    other.songs[0].id = Some(Uuid::from_u128(203));
    other.title.push_str(" (Deluxe)");
    folder.files[0].tags.album = other.title.clone();
    record.editions.push(other);
    let result = match_folder(&folder, &[record]);
    assert_eq!(result.edition.id, Some(Uuid::from_u128(103)));
    assert_eq!(
        result.songs[0].outcome,
        Outcome::Match(Uuid::from_u128(203))
    );
}

#[test]
fn the_title_check_applies_only_to_new_albums() {
    let (mut folder, mut record) = fixture();
    folder.current = Some(record.id);
    folder.manual = true;
    for song in &mut record.editions[0].songs {
        song.title = "Flint Lake".into();
        song.duration_ms = Some(300_000);
    }
    let d = match_folder(&folder, &[record]);
    assert_eq!(result(&d.album), (Outcome::Match(GROUP), "manual"));
}
#[test]
fn a_song_can_match_when_its_album_cannot() {
    let (mut folder, _) = fixture();
    let file = &mut folder.files[0];
    file.candidates.push(Recording {
        id: FIRST,
        title: file.title.clone(),
        artists: file.artists.clone(),
        duration_ms: file.duration_ms,
        ..Default::default()
    });
    file.title.push_str(" (Original Mix)");
    assert_eq!(
        result(&match_folder(&folder, &[]).songs[0]),
        (Outcome::Match(FIRST), "only_candidate")
    );
}
#[test]
fn a_proposal_must_improve_the_current_version() {
    let (mut folder, record) = fixture();
    let file = &mut folder.files[0];
    file.current = Some(Recording {
        id: Uuid::from_u128(333),
        title: file.title.clone(),
        duration_ms: Some(180_000),
        ..Default::default()
    });
    file.proposed = Some(SECOND);
    let decision = match_folder(&folder, std::slice::from_ref(&record));
    assert_eq!(
        result(&decision.songs[0]),
        (Outcome::Match(Uuid::from_u128(333)), "version_differs")
    );
    folder.files[0].proposed = Some(FIRST);
    assert_eq!(
        result(&match_folder(&folder, &[record]).songs[0]),
        (Outcome::Match(FIRST), "version_proposed")
    );
}
#[test]
fn a_withdrawn_tag_no_longer_blocks_a_listed_recording() {
    let (mut folder, record) = fixture();
    folder.files[0].ids.insert("apple".into(), "112".into());
    assert_eq!(
        match_folder(&folder, std::slice::from_ref(&record)).songs[0].outcome,
        Outcome::Review
    );
    folder.files[0].id_gone = true;
    assert_eq!(
        match_folder(&folder, &[record]).songs[0].outcome,
        Outcome::Match(FIRST)
    );
}

#[test]
fn a_release_number_needs_a_song_on_that_edition() {
    let (mut folder, mut record) = fixture();
    let id = Uuid::from_u128(0x0000_0000_0000_4000_8000_0000_0000_0321);
    folder
        .ids
        .insert("musicbrainz_release".into(), id.to_string());
    record.is_group = false;
    record.id = id;
    record.editions[0].id = id;
    let mut other = record.editions[0].clone();
    other.id = RELEASE;
    record.editions.push(other);
    for song in &mut record.editions[0].songs {
        song.title = "Slate Orchard".into();
    }
    let decision = match_folder(&folder, std::slice::from_ref(&record));
    assert_eq!(
        result(&decision.album),
        (Outcome::Review, "album_tracks_differ")
    );
    assert_eq!(decision.edition.id, None);
    folder.current = Some(id);
    assert_eq!(
        match_folder(&folder, std::slice::from_ref(&record))
            .album
            .outcome,
        Outcome::Review
    );
    folder.manual = true;
    assert_eq!(
        result(&match_folder(&folder, &[record]).album),
        (Outcome::Match(id), "manual")
    );
}

#[test]
fn missing_evidence_leaves_an_existing_match_in_place() {
    let (mut folder, mut record) = fixture();
    folder.ids.insert("apple".into(), "8634".into());
    record.ids = folder.ids.clone();
    record.is_group = false;
    record.id = RELEASE;
    let compare = |folder: &Folder, record: &Candidate| {
        let records = std::slice::from_ref(record);
        assert_eq!(match_folder(folder, records).album.outcome, Outcome::Review);
        let mut existing = folder.clone();
        existing.current = Some(RELEASE);
        assert_eq!(
            result(&match_folder(&existing, records).album),
            (Outcome::Match(RELEASE), "current")
        );
    };
    for track in &mut record.editions[0].songs {
        track.duration_ms = None;
    }
    compare(&folder, &record);
    record.editions[0].songs.clear();
    compare(&folder, &record);
    record.editions.clear();
    compare(&folder, &record);
    for file in &mut folder.files {
        file.duration_ms = None;
    }
    compare(&folder, &record);
}

#[test]
fn a_shop_number_needs_a_title_or_recording_code_and_a_length() {
    let (mut folder, mut record) = fixture();
    folder.ids.insert("apple".into(), "7521".into());
    folder.files.truncate(1);
    record.ids = folder.ids.clone();
    record.is_group = false;
    record.id = RELEASE;
    let decide = |folder: &Folder, record: &Candidate| {
        match_folder(folder, std::slice::from_ref(record))
            .album
            .outcome
    };
    record.editions[0].songs[0].title = "Paper Dune".into();
    assert_eq!(decide(&folder, &record), Outcome::Review);
    record.editions[0].songs[0]
        .aliases
        .push(folder.files[0].title.clone());
    assert_eq!(decide(&folder, &record), Outcome::Match(RELEASE));
    record.editions[0].songs[0].aliases.clear();
    folder.files[0].isrc = "XY-ABC-15-34567".into();
    record.editions[0].songs[0]
        .ids
        .insert("isrc".into(), "XYABC1534567".into());
    assert_eq!(decide(&folder, &record), Outcome::Match(RELEASE));
    for length in [None, Some(0), Some(410_000)] {
        record.editions[0].songs[0].duration_ms = length;
        assert_eq!(decide(&folder, &record), Outcome::Review);
    }
    record.editions.clear();
    assert_eq!(decide(&folder, &record), Outcome::Review);
}

#[test]
fn one_hit_cannot_outvote_a_clear_majority_against_the_identifier() {
    let (mut folder, mut record) = fixture();
    folder.ids.insert("deezer".into(), "576".into());
    record.ids = folder.ids.clone();
    record.is_group = false;
    record.id = RELEASE;
    folder.files[1].title = "Folded Lake".into();
    let decide = |folder: &Folder| {
        match_folder(folder, std::slice::from_ref(&record))
            .album
            .outcome
    };
    assert_eq!(decide(&folder), Outcome::Match(RELEASE));
    folder.files.push(File {
        title: "Tin Petal".into(),
        ..Default::default()
    });
    assert_eq!(decide(&folder), Outcome::Match(RELEASE));
    folder.files[2].duration_ms = Some(170_000);
    assert_eq!(decide(&folder), Outcome::Review);
}

#[test]
fn an_unsupported_barcode_is_doubtful_even_with_the_same_album_title() {
    let (mut folder, mut record) = fixture();
    folder.files[0].tags.barcode = "12345670".into();
    record.editions[0].barcode = Some("12345670".into());
    for song in &mut record.editions[0].songs {
        song.title = "Violet Screw".into();
    }
    for title in [folder.title.clone(), "Mica Dust".into()] {
        record.title = title;
        let answer = match_folder(&folder, std::slice::from_ref(&record));
        assert_eq!(answer.album.outcome, Outcome::Review);
        assert_eq!(answer.edition.id, None);
    }
}

#[test]
fn identical_barcode_releases_can_name_their_group() {
    let (mut folder, mut first) = fixture();
    folder.files[0].tags.barcode = "12345670".into();
    first.id = RELEASE;
    first.group = Some(GROUP);
    first.is_group = false;
    first.title = "Mica Dust".into();
    first.editions[0].barcode = Some("12345670".into());
    let mut second = first.clone();
    second.id = Uuid::from_u128(103);
    second.editions[0].id = second.id;
    let decision = match_folder(&folder, &[first.clone(), second.clone()]);
    assert_eq!(result(&decision.album), (Outcome::Match(GROUP), "barcode"));
    assert_eq!(decision.edition.id, Some(RELEASE));
    assert!(decision.edition.tied);
    assert_eq!(decision.songs[0].outcome, Outcome::Match(FIRST));
    second.group = None;
    assert!(!matches!(
        match_folder(&folder, &[first, second]).album.outcome,
        Outcome::Match(_)
    ));
}

#[test]
fn callers_can_cover_every_reason_once() {
    use heya_match::ALL_REASONS;
    assert!(ALL_REASONS.windows(2).all(|pair| pair[0] < pair[1]));
    for code in ALL_REASONS {
        assert!(
            !code.is_empty() && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'_'),
            "{code}"
        );
    }
    for code in [
        "version_differs",
        "album_tracks",
        "album_track",
        "fingerprint",
        "missing_lengths_and_list",
    ] {
        assert!(ALL_REASONS.contains(&code), "{code}");
    }
}
