//! Read music tags and compare titles and credits.
use crate::{File, Folder, Ids};

use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use uuid::Uuid;
pub fn issued(id: &str) -> bool {
    Uuid::parse_str(id.trim()).is_ok_and(|id| (1..=8).contains(&id.get_version_num()))
}

pub fn store_number(value: &str, letter: char) -> Option<u64> {
    let value = value.trim().to_ascii_lowercase();
    let start = [8, 4, 4, 4]
        .map(|n| letter.to_string().repeat(n) + "-")
        .concat();
    let digits = value.strip_prefix(&start)?.trim_start_matches(letter);
    (value.len() == 36 && !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
        .then(|| digits.parse().ok())?
        .filter(|n| *n > 0)
}

pub fn gtin(tag: &str) -> Option<String> {
    let code: String = tag.chars().filter(|c| !matches!(c, ' ' | '-')).collect();
    if !matches!(code.len(), 8 | 12 | 13 | 14) || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let sum: u32 = code
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 1 } else { 3 })
        .sum();
    (sum.is_multiple_of(10) && code.bytes().any(|b| b != b'0')).then_some(code)
}

pub fn isrc(tag: &str) -> Option<String> {
    let code: String = tag
        .chars()
        .filter(|c| !matches!(c, ' ' | '-'))
        .collect::<String>()
        .to_ascii_uppercase();
    let bytes = code.as_bytes();
    (bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..5].iter().all(u8::is_ascii_alphanumeric)
        && bytes[5..].iter().all(u8::is_ascii_digit))
    .then_some(code)
}
pub const EVERYONE: [&str; 38] = [
    "Various",
    "VA",
    "Various Artist",
    "Various Artists",
    "Verschiedene Interpreten",
    "Artisti vari",
    "مختلف الفنانين",
    "розныя выканаўцы",
    "Различни изпълнители",
    "diversos artistes",
    "Různí interpreti",
    "Artistiaid Amrywiol",
    "Diverse kunstnere",
    "Diverse Interpreten",
    "Διάφοροι Καλλιτέχνες",
    "Pluraj artistoj",
    "Varios artistas",
    "Erinevad esitajad",
    "Hainbat artista",
    "هنرمندان مختلف",
    "Eri esittäjiä",
    "Multi‐interprètes",
    "אמנים שונים",
    "ヴァリアス・アーティスト",
    "여러 아티스트",
    "Įvairūs atlikėjai",
    "Разни изведувачи",
    "Diverse Artister",
    "Diverse Artiesten",
    "Różni wykonawcy",
    "Vários artistas",
    "Разные артисты",
    "Blandade artister",
    "รวมศิลปิน",
    "Різні виконавці",
    "Nhiều ca sĩ",
    "群星",
    "Various Artitsts",
];

/// Whether a folder or tag means a compilation of several artists.
pub fn everyone(name: &str) -> bool {
    let name = name_key(name);
    EVERYONE.iter().any(|one| name_key(one) == name)
}

pub fn name_key(title: &str) -> String {
    title
        .nfkc()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

/// An album title without its guest. Sources name guests in the credit.
/// Whether two titles name the same volume of a series, as "Dance 20" and
/// "Dance, Vol. 20" do. Its songs still have to prove it.
pub fn same_volume(a: &str, b: &str) -> bool {
    let words = |title: &str| -> Vec<String> {
        title
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|word| !matches!(*word, "" | "vol" | "volume" | "the"))
            .map(|word| match word.trim_start_matches('0') {
                "" => word.to_owned(),
                bare => bare.to_owned(),
            })
            .collect()
    };
    let (a, b) = (words(a), words(b));
    !a.is_empty() && a == b
}

pub fn album_key(title: &str) -> String {
    let lower = title.to_lowercase();
    let guest = [
        "(feat", "[feat", "(ft.", "[ft.", "(with ", " feat. ", " ft. ",
    ]
    .iter()
    .filter_map(|marker| lower.find(marker))
    .min();
    let Some(at) = guest else {
        return name_key(&lower);
    };
    // A remix or edition note after the guest still names another release.
    let rest = &lower[at..];
    let tail = if rest.starts_with(['(', '[']) {
        rest.find([')', ']']).map_or("", |end| &rest[end + 1..])
    } else {
        [" (", " [", " - "]
            .iter()
            .filter_map(|marker| rest.find(marker))
            .min()
            .map_or("", |start| &rest[start..])
    };
    name_key(&format!("{}{tail}", &lower[..at]))
}

/// The text before the source tag that ends a rip's title: "X WEB", "X [CDM]"
/// or "X-Promo CDS". Brackets mark a tag in any spelling. Without them only
/// capitals do. Release groups name their files so, wherever they are kept.
/// The songs still have to prove the shorter title.
fn cut_tag(title: &str) -> Option<&str> {
    let title = title.trim();
    if let Some(inner) = title.strip_suffix([')', ']'])
        && let Some((head, tag)) = inner.rsplit_once(['(', '['])
    {
        return source_tag(&tag.trim().to_ascii_uppercase()).then(|| head.trim_end());
    }
    let (head, tag) = title.rsplit_once([' ', '-'])?;
    source_tag(tag).then(|| head.trim_end_matches([' ', '-']))
}

fn source_tag(tag: &str) -> bool {
    matches!(
        tag,
        "WEB" | "CDS" | "CDM" | "CDR" | "VLS" | "VINYL" | "PROMO CDS" | "PROMO CDM"
    )
}

/// Other readings of an album title that ends in the source tag of a rip:
/// "X EP WEB" reads "X EP" and then "X". A title can truly end in such a
/// word, so a caller tries the untouched title first.
pub fn untagged(title: &str) -> Vec<&str> {
    let Some(head) = cut_tag(title).filter(|head| !head.is_empty()) else {
        return Vec::new();
    };
    let mut readings = vec![head];
    if let Some((short, last)) = head.rsplit_once([' ', '-'])
        && (last.eq_ignore_ascii_case("ep") || last.eq_ignore_ascii_case("promo"))
    {
        readings.push(short.trim_end_matches([' ', '-']));
    }
    readings
}

// Our artist is the whole credit or one of its names. A folder names one
// artist, and a joint album names its other artists too.
pub fn credited(ours: &str, credit: &str) -> bool {
    let ours = name_key(ours);
    if ours.is_empty() {
        return false;
    }
    let mut names = credit.to_lowercase();
    for separator in [
        ";",
        " & ",
        " and ",
        " x ",
        " × ",
        " + ",
        " vs. ",
        " vs ",
        " feat. ",
        " ft. ",
        " featuring ",
        " presents ",
        " pres. ",
        " / ",
    ] {
        names = names.replace(separator, ",");
    }
    name_key(credit) == ours || names.split(',').any(|name| name_key(name) == ours)
}

/// Whether our artist is one of the main names of a credit, not only a guest.
pub fn leads(ours: &str, credit: &str) -> bool {
    let lower = credit.to_lowercase();
    let guest = [" feat. ", " ft. ", " featuring ", "(feat", "(ft."]
        .iter()
        .filter_map(|marker| lower.find(marker))
        .min();
    credited(ours, guest.map_or(lower.as_str(), |at| &lower[..at]))
}

/// A song title without the notes that name no other recording: "(feat. …)" and
/// "(Original Mix)". Returns the guests named in the notes too. None when the
/// title has no such note. Every other note names a version and stays.
pub fn bare_song(title: &str) -> Option<(String, Vec<String>)> {
    let mut text = title.trim().to_owned();
    let mut guests = Vec::new();
    loop {
        let lower = text.to_ascii_lowercase();
        if let Some(head) = lower.strip_suffix(" - original mix") {
            text.truncate(head.len());
            continue;
        }
        let note = lower.match_indices(['(', '[']).find_map(|(at, open)| {
            let close = if open == "(" { ')' } else { ']' };
            let end = at + lower[at..].find(close)?;
            let inner = &lower[at + 1..end];
            let guest = ["feat. ", "feat ", "ft. ", "ft ", "featuring "]
                .iter()
                .find(|marker| inner.starts_with(*marker))
                .map(|marker| at + 1 + marker.len());
            (guest.is_some() || inner == "original mix").then_some((at, end, guest))
        });
        let Some((at, end, guest)) = note else {
            break;
        };
        if let Some(start) = guest {
            guests.push(text[start..end].trim().to_owned());
        }
        text.replace_range(at..=end, "");
    }
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (text != title.trim() && !text.is_empty()).then_some((text, guests))
}

/// Readings of an album title, each of which its songs still have to prove: as
/// it is, without the source tag of a rip, without a catalog number and the
/// album's artist in front, and without notes in brackets.
pub fn album_readings<'a>(title: &'a str, artist: &str) -> Vec<&'a str> {
    let mut readings = vec![title];
    readings.extend(untagged(title));
    readings.extend(after_number(title, artist));
    readings.extend(after_episode(title));
    let mut base = readings[readings.len() - 1];
    while let Some(bare) = unbracketed(base) {
        readings.push(bare);
        base = bare;
    }
    let mut seen = std::collections::BTreeSet::new();
    readings.retain(|reading| {
        let key = album_key(reading);
        !key.is_empty() && seen.insert(key)
    });
    readings
}

fn after_episode(title: &str) -> Option<&str> {
    let (label, rest) = title.trim().split_at_checked(4)?;
    if !label.eq_ignore_ascii_case("asot") {
        return None;
    }
    let rest = rest.trim_start();
    let tail = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    if tail.len() == rest.len() || !tail.starts_with(' ') {
        return None;
    }
    tail.split_once(" - ").map(|(_, title)| title.trim())
}

/// "ABC123 Artist - Title" reads "Title" when Artist is the album's artist.
/// Labels sell releases under their catalog number.
pub fn after_number<'a>(title: &'a str, artist: &str) -> Option<&'a str> {
    let title = title.trim();
    let rest = title.trim_start_matches(char::is_alphabetic);
    if rest.len() == title.len() {
        return None;
    }
    // "ABC123" and "ABC 123" are one number.
    let rest = rest.strip_prefix(' ').unwrap_or(rest);
    let tail = rest.trim_start_matches(|c: char| c.is_ascii_digit());
    if tail.len() == rest.len() || !tail.starts_with(' ') {
        return None;
    }
    let (credit, name) = tail.trim_start().split_once(" - ")?;
    leads(artist, credit).then(|| name.trim())
}

fn unbracketed(title: &str) -> Option<&str> {
    let inner = title.trim_end().strip_suffix([')', ']'])?;
    let (head, _) = inner.rsplit_once(['(', '['])?;
    Some(head.trim_end()).filter(|head| !head.is_empty())
}

pub fn same_name(kind: &str, a: &str, b: &str) -> bool {
    if matches!(kind, "release_group" | "release") {
        album_key(a) == album_key(b)
    } else {
        name_key(a) == name_key(b)
    }
}

pub fn fold(value: &str) -> String {
    let mut text: String = value
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .flat_map(char::to_lowercase)
        .collect();
    text = text.replace(['‐', '‑'], "-");
    for open in ["(feat", "[feat", "(ft.", "[ft."] {
        while let Some(at) = text.find(open) {
            let close = if open.starts_with('(') { ')' } else { ']' };
            let Some(end) = text[at..].find(close) else {
                break;
            };
            text.replace_range(at..=at + end, "");
        }
    }
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn plain(value: &str) -> String {
    let mut text = fold(value);
    for same in ["(original mix)", "[original mix]", " - original mix"] {
        text = text.replace(same, "");
    }
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

pub fn base(name: &str) -> String {
    let bare = plain(name.split(['(', '[']).next().unwrap_or_default());
    if bare.is_empty() { plain(name) } else { bare }
}

pub fn unguested(title: &str) -> String {
    let bare = bare_song(title);
    plain(bare.as_ref().map_or(title, |(title, _)| title))
}

pub fn barcode(files: &[File]) -> Option<String> {
    unique_barcode(files.iter().map(|f| f.tags.barcode.as_str()))
}
/// The one valid barcode in a set of tags, ignoring leading zeros.
pub fn unique_barcode<'a>(tags: impl Iterator<Item = &'a str>) -> Option<String> {
    let mut codes: Vec<String> = tags.filter_map(gtin).collect();
    // One code is written with and without its leading zeros.
    codes.sort_by(|a, b| a.trim_start_matches('0').cmp(b.trim_start_matches('0')));
    codes.dedup_by(|a, b| a.trim_start_matches('0') == b.trim_start_matches('0'));
    match codes.len() {
        1 => codes.pop(),
        _ => None,
    }
}

pub fn same_code(a: &str, b: &str) -> bool {
    gtin(a)
        .zip(gtin(b))
        .is_some_and(|(a, b)| a.trim_start_matches('0') == b.trim_start_matches('0'))
}

fn unique<T: Eq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|other| other == first).then_some(first)
}

pub fn recording_code(file: &File) -> Option<String> {
    unique(
        file.isrc
            .split([';', '/', ','])
            .chain(file.ids.get("isrc").into_iter().map(String::as_str))
            .filter_map(isrc),
    )
}

/// Join the two numbers that can name the same shop entry.
pub fn combine_numbers(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(a), Some(b)) if a != b => None,
        _ => a.or(b),
    }
}

pub fn tagged_number<'a>(tags: impl Iterator<Item = &'a str>, letter: char) -> Option<u64> {
    unique(tags.filter_map(|v| store_number(v, letter)))
}

pub fn shop_number<'a>(tags: impl Iterator<Item = &'a str>) -> Option<u64> {
    unique(tags.filter_map(|v| v.trim().parse::<u64>().ok().filter(|n| *n > 0)))
}

pub fn unique_isrc<'a>(tags: impl Iterator<Item = &'a str>) -> Option<String> {
    unique(tags.flat_map(|v| v.split([';', '/', ','])).filter_map(isrc))
}

pub fn store_clue(files: &[File], album: bool) -> Option<u64> {
    let values = |key: &'static str| {
        files
            .iter()
            .filter_map(move |file| file.ids.get(key).map(String::as_str))
    };
    if album {
        combine_numbers(
            tagged_number(values("musicbrainz_releasegroup"), 'b'),
            tagged_number(values("musicbrainz_release"), 'd'),
        )
    } else {
        combine_numbers(
            tagged_number(values("musicbrainz"), 'e'),
            shop_number(values("deezer")),
        )
    }
}

pub fn album_ids(folder: &Folder) -> Ids {
    let mut ids = folder.ids.clone();
    for key in ["musicbrainz", "musicbrainz_release", "apple", "deezer"] {
        if !ids.contains_key(key)
            && let Some(value) = unique(folder.files.iter().filter_map(|file| {
                let tag = match key {
                    "musicbrainz" => "musicbrainz_releasegroup",
                    "apple" => "apple_album",
                    "deezer" => "deezer_album",
                    _ => key,
                };
                file.ids.get(tag)
            }))
        {
            ids.insert(key.into(), value.clone());
        }
    }
    ids.retain(|key, value| match key.as_str() {
        "musicbrainz" | "musicbrainz_release" => issued(value),
        "apple" | "deezer" => !value.trim().is_empty(),
        _ => false,
    });
    if folder.id_gone {
        if ids.remove("musicbrainz").is_none() || barcode(&folder.files).is_some() {
            ids.remove("musicbrainz_release");
        }
        ids.remove("deezer");
        ids.remove("apple");
    }
    if ids.contains_key("musicbrainz") {
        ids.remove("musicbrainz_release");
        ids.remove("deezer");
    }
    ids
}

pub fn album_name(folder: &Folder) -> &str {
    if !folder.title.trim().is_empty() {
        return &folder.title;
    }
    if let Some(album) = unique(
        folder
            .files
            .iter()
            .map(|f| f.tags.album.as_str())
            .filter(|a| !a.is_empty()),
    ) {
        return album;
    }
    let name = folder.name.trim().trim_end_matches('/');
    let album = if disc(name) {
        name.rsplit_once('/').map_or("", |(parent, _)| parent)
    } else {
        name
    };
    album.rsplit('/').next().unwrap_or_default()
}

pub fn album_artist(folder: &Folder) -> &str {
    let artist = if folder.album_artist.is_empty() {
        unique(
            folder
                .files
                .iter()
                .map(|f| f.album_artist.as_str())
                .filter(|s| !s.is_empty()),
        )
        .unwrap_or_default()
    } else {
        &folder.album_artist
    };
    if everyone(artist) {
        "Various Artists"
    } else {
        artist
    }
}
#[cfg(test)]
mod tag_cases {
    use super::*;
    #[test]
    fn artist_and_title_readings() {
        for (a, b, lead) in [
            ("Amber Vale", "Tilo feat. Amber Vale", false),
            ("Tilo", "Tilo & Oryn", true),
            ("Or", "Oryn", false),
        ] {
            assert_eq!(leads(a, b), lead);
        }
        for name in ["VA", "Various Artists", "群星", "Diverse kunstnere"] {
            assert!(everyone(name));
        }
        assert!(!everyone("Various Kites"));
        assert!(same_volume("Quartz 07", "Quartz Vol. 7"));
        assert_eq!(untagged("Moon Jet EP WEB"), ["Moon Jet EP", "Moon Jet"]);
        assert_eq!(
            bare_song("Pale Mist (feat. Fael) [Original Mix]"),
            Some(("Pale Mist".into(), vec!["Fael".into()]))
        );
        assert_eq!(bare_song("Pale Mist (Live)"), None);
    }
    #[test]
    fn only_valid_codes_are_evidence() {
        for (raw, expected) in [
            ("1234-5670", Some("12345670")),
            ("00000000", None),
            ("12345671", None),
        ] {
            assert_eq!(gtin(raw).as_deref(), expected);
        }
        assert_eq!(
            store_number("bbbbbbbb-bbbb-bbbb-bbbb-bbbbbbb00123", 'b'),
            Some(123)
        );
    }
}

pub fn disc(folder: &str) -> bool {
    let name = folder.rsplit('/').next().unwrap_or(folder).to_lowercase();
    ["cd", "disc", "disk"].iter().any(|word| {
        name.strip_prefix(word).is_some_and(|number| {
            let number = number.trim_matches([' ', '-', '_', '.']);
            !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit())
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_catalog_number_is_read_over_only_before_the_albums_artist() {
        for title in [
            "XY007 Tilo Amber - Smoke Vale",
            "XY 007 Tilo Amber - Smoke Vale",
        ] {
            assert_eq!(after_number(title, "Tilo Amber"), Some("Smoke Vale"));
        }
        assert_eq!(
            after_number("XY7 Tilo Amber & Bo - Smoke Vale", "Tilo Amber"),
            Some("Smoke Vale")
        );
        for title in [
            "XY007 Somebody Else - Smoke Vale",
            "XY007 Tilo Amber Smoke Vale",
            "Tilo Amber - Smoke Vale",
            "007 Tilo Amber - Smoke Vale",
        ] {
            assert_eq!(after_number(title, "Tilo Amber"), None, "{title}");
        }
    }

    #[test]
    fn a_recording_code_has_a_country_an_owner_and_seven_digits() {
        for tag in ["NLABC1234567", " nl-abc-12-34567 ", "NLA121234567"] {
            assert!(isrc(tag).is_some(), "{tag}");
        }
        for tag in [
            "",
            "0",
            "NLABC123456",
            "12ABC1234567",
            "NLABC12345X7",
            "0aXXXXXXXXX1",
        ] {
            assert_eq!(isrc(tag), None, "{tag}");
        }
    }
}

/// A caller that will check the track lists later can accept a provisional title match.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TitleEvidence {
    /// Require at least one measured file or a track list.
    Files { measured: bool },
    /// Compare a search page before fetching its records, even if a record is pending.
    Provisional,
}

/// One search result of the requested kind. An unpublished result can still make a title ambiguous.
pub struct AlbumTitle<'a> {
    pub title: &'a str,
    pub year: Option<i32>,
    pub artist: Option<&'a str>,
    pub listed: bool,
    pub pending: bool,
}

/// The index of the unique album with the requested title, year and credit.
pub fn title_pick(
    title: &str,
    year: i32,
    artist: &str,
    hits: &[AlbumTitle<'_>],
    evidence: TitleEvidence,
) -> Option<usize> {
    if matches!(evidence, TitleEvidence::Files { .. }) && hits.iter().any(|hit| hit.pending) {
        return None;
    }
    for title in std::iter::once(title).chain(untagged(title)).map(album_key) {
        if title.is_empty() {
            continue;
        }
        let mut found = hits.iter().enumerate().filter(|(_, hit)| {
            album_key(hit.title) == title
                && hit.year == Some(year)
                && hit.artist.is_some_and(|credit| credited(artist, credit))
        });
        if let Some((at, hit)) = found.next() {
            return (found.next().is_none()
                && (!matches!(evidence, TitleEvidence::Files { measured: false }) || hit.listed))
                .then_some(at);
        }
    }
    None
}

#[cfg(test)]
mod provisional {
    use super::*;
    #[test]
    fn a_lookup_can_identify_a_title_before_its_tracks_arrive() {
        for (pending, listed) in [(true, true), (false, false)] {
            let hits = [AlbumTitle {
                title: "Fog Brick",
                year: Some(2042),
                artist: Some("Tilo Amber"),
                listed,
                pending,
            }];
            let pick = |mode| title_pick("Fog Brick", 2042, "Tilo Amber", &hits, mode);
            assert_eq!(pick(TitleEvidence::Provisional), Some(0));
            assert_eq!(pick(TitleEvidence::Files { measured: false }), None);
        }
    }
}
pub fn agreed_shop_id(rows: Vec<(String, String, String)>) -> Ids {
    if rows.iter().any(|(_, lo, hi)| lo != hi) {
        return Ids::new();
    }
    // Ask one source for its own ID. File tags do not establish a crosswalk.
    let mut ids = Ids::new();
    for (key, value, _) in rows {
        if value.len() <= 18
            && value
                .parse::<u64>()
                .is_ok_and(|n| n > 0 && n.to_string() == value)
        {
            let scheme = if key.contains("deezer") {
                "deezer"
            } else {
                "apple"
            };
            ids.insert(scheme.to_owned(), value);
            break;
        }
    }
    ids
}

#[cfg(test)]
mod numbers {
    use super::*;
    #[test]
    fn conflicting_file_tags_cannot_select_an_id() {
        assert_eq!(combine_numbers(Some(98), Some(97)), None);
        assert_eq!(shop_number(["0", "82", "082"].into_iter()), Some(82));
        assert_eq!(
            unique_isrc(["XYZZZ2034567;xy-zzz-20-34567"].into_iter()),
            Some("XYZZZ2034567".into())
        );
        assert_eq!(
            unique_isrc(["XYZZZ2034567", "XYZZZ2034568"].into_iter()),
            None
        );
        assert!(agreed_shop_id(vec![("apple".into(), "21".into(), "22".into())]).is_empty());
    }
}
