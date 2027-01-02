//! Match each file against the album track lists.
use crate::reason;
use crate::{
    Answer, Candidate, File, Folder, Ids as Claims, Recording as Hit, Track as Link, evidence,
    storefront,
    versions::{
        Agreement, LISTED_MS, Rule, SAME_CUT_MS, Word, agreement as compared, only_edit_differs,
        only_fit, same_cut, same_names, spelled, words,
    },
};
use std::collections::{BTreeSet, HashMap};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use uuid::Uuid;
const WHOLE: usize = 5;
fn plain(text: &str) -> String {
    text.nfkd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
}

/// A title without the featured artists, which tags and records put
/// differently.
fn unfeatured(title: &str) -> String {
    let mut text = plain(title).replace('[', "(").replace(']', ")");
    let named = |rest: &str| {
        ["feat", "ft", "featuring"].iter().any(|word| {
            rest.strip_prefix(word)
                .is_some_and(|rest| rest.starts_with(['.', ' ']))
        })
    };
    let mut from = 0;
    while let Some(open) = text[from..].find('(').map(|at| at + from) {
        if !named(&text[open + 1..]) {
            from = open + 1;
            continue;
        }
        let mut depth = 0;
        let close = text[open..].char_indices().find_map(|(at, c)| {
            depth += i32::from(c == '(') - i32::from(c == ')');
            (depth == 0).then_some(open + at + 1)
        });
        text.replace_range(open..close.unwrap_or(text.len()), " ");
        from = open;
    }
    // Unbracketed, "ft" without its dot can be feet.
    let credited = |rest: &str| {
        ["feat ", "feat.", "ft.", "featuring "]
            .iter()
            .any(|mark| rest.starts_with(mark))
    };
    while let Some(at) = text
        .match_indices(' ')
        .find_map(|(at, _)| credited(&text[at + 1..]).then_some(at))
    {
        let rest = &text[at + 1..];
        let end = [rest.find('('), rest.find(" - ")]
            .into_iter()
            .flatten()
            .min()
            .map_or(text.len(), |end| at + 1 + end);
        text.replace_range(at..end, "");
    }
    text
}

fn letters(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// The title to compare, and whether it named the original mix, which many
/// stores leave out.
pub fn key(title: &str) -> (String, bool) {
    let mut text = unfeatured(title);
    let mut original = false;
    for mark in ["(original mix)", "- original mix"] {
        original |= text.contains(mark);
        text = text.replace(mark, " ");
    }
    (letters(&text), original)
}

/// The title of any version of the song.
pub fn base(title: &str) -> String {
    let text = unfeatured(title);
    let bare = text.split(" - ").next().unwrap_or(&text);
    let bare = letters(bare.split('(').next().unwrap_or_default());
    if bare.is_empty() {
        letters(&text)
    } else {
        bare
    }
}

fn versions(title: &str) -> BTreeSet<Word> {
    let mut found = words(&unfeatured(title));
    // Accent folding takes the voicing marks of kana along.
    if title
        .chars()
        .any(|c| ('\u{30a1}'..='\u{30fa}').contains(&c))
    {
        found.extend(words(title));
    }
    found
}

#[derive(Default)]
pub struct Song {
    pub title: String,
    pub album_title: String,
    pub duration_ms: Option<i64>,
    pub disc: Option<i32>,
    pub number: Option<i32>,
}
impl Song {
    fn fits(&self, link: &Link, near: bool) -> bool {
        self.duration_ms
            .zip(link.duration_ms)
            .is_some_and(|(a, b)| {
                // Far off, both titles have to say the same about the version.
                same_cut(a, b)
                    || !near
                        && only_fit(a, b)
                        && spelled(&unfeatured(&self.title)) == spelled(&unfeatured(&link.title))
            })
    }

    /// Whether a title names no one and nothing that ours lacks, or ours it.
    fn names_agree(&self, title: &str) -> bool {
        same_names(
            &unfeatured(&self.title),
            &unfeatured(title),
            &plain(&self.album_title),
        )
    }

    /// The version words of a title. One that the album's own title holds
    /// tells no versions apart.
    pub fn versions(&self, title: &str) -> BTreeSet<Word> {
        let album = versions(&self.album_title);
        let mut words = versions(title);
        words.retain(|word| !album.contains(word));
        words
    }
}

fn recordings<'a>(links: &[&'a Link]) -> impl Iterator<Item = (Uuid, &'a Link)> {
    links
        .iter()
        .filter_map(|&link| Some((link.id.filter(|id| !id.is_nil())?, link)))
}
/// The one recording on the list with the song's title and length. A store's
/// copies count only when MusicBrainz lists no such recording.
pub fn titled(song: &Song, links: &[&Link]) -> Option<Uuid> {
    titled_within(song, links, true)
        .or_else(|| titled_within(song, links, false))
        .or_else(|| unmeasured(song, links))
}

/// The only recording on the list with the song's title, when no edition says
/// how long it is.
fn unmeasured(song: &Song, links: &[&Link]) -> Option<Uuid> {
    let wanted = key(&song.title);
    if wanted.0.is_empty() {
        return None;
    }
    let mut only = None;
    for (id, link) in recordings(links) {
        let mut titles = std::iter::once(&link.title).chain(link.aliases.iter());
        if !titles.any(|title| key(title) == wanted) {
            continue;
        }
        if link.duration_ms.is_some_and(|ms| ms > 0) || only.is_some_and(|other| other != id) {
            return None;
        }
        only = Some(id);
    }
    only
}

fn titled_within(song: &Song, links: &[&Link], near: bool) -> Option<Uuid> {
    let (wanted, original) = key(&song.title);
    if wanted.is_empty() {
        return None;
    }
    for store in [false, true] {
        let mut found = BTreeSet::new();
        let mut dropped = false;
        for (id, link) in recordings(links) {
            if link.store != store || !song.fits(link, near) {
                continue;
            }
            for title in std::iter::once(&link.title).chain(link.aliases.iter()) {
                let (other, mix) = key(title);
                if other == wanted {
                    found.insert(id);
                    dropped |= mix != original;
                }
            }
        }
        let mut found = found.into_iter();
        let Some(id) = found.next() else {
            continue;
        };
        // A store's copy of the same song is not another version of it.
        let length = recordings(links)
            .find(|(other, _)| *other == id)
            .and_then(|(_, link)| link.duration_ms);
        let copy = |link: &Link| {
            link.store
                && key(&link.title).0 == wanted
                && length
                    .zip(link.duration_ms)
                    .is_some_and(|(a, b)| same_cut(a, b))
        };
        // "(Original Mix)" is the bare title only when no other version of
        // the song has this length.
        let other = dropped
            && recordings(links).any(|(other, link)| {
                other != id
                    && song.fits(link, near)
                    && !copy(link)
                    && base(&link.title) == base(&song.title)
            });
        return (found.next().is_none() && !other).then_some(id);
    }
    None
}

/// The candidates of the lookup that the list holds, at the song's length.
#[derive(Debug)]
pub enum Offer {
    Nothing,
    /// The list holds no candidate.
    Unlisted,
    /// The list holds no other candidate.
    Only(Uuid),
    /// One entry, whose record has to say the version that the list leaves out.
    Noted(Uuid),
    Several(Vec<Uuid>),
}

fn offered(song: &Song, candidates: &[Hit], links: &[&Link]) -> Offer {
    let is = |hit: &Hit, id: Uuid, link: &Link| {
        hit.id == id
            || hit.ids.iter().any(|(key, value)| {
                matches!(key.as_str(), "apple" | "deezer" | "musicbrainz")
                    && link.ids.get(key) == Some(value)
            })
    };
    offered_by(song, links, |_, id, link| {
        candidates.iter().any(|hit| is(hit, id, link))
    })
}

/// The caller resolves the provider IDs attached to each track.
pub fn offered_by(
    song: &Song,
    links: &[&Link],
    offered: impl Fn(usize, Uuid, &Link) -> bool,
) -> Offer {
    match offered_within(song, links, &offered, true) {
        // Several with other lengths say nothing about ours.
        Offer::Nothing => match offered_within(song, links, &offered, false) {
            Offer::Several(_) => Offer::Nothing,
            offer => offer,
        },
        offer => offer,
    }
}

fn offered_within(
    song: &Song,
    links: &[&Link],
    offered: &impl Fn(usize, Uuid, &Link) -> bool,
    near: bool,
) -> Offer {
    let mut on = BTreeSet::new();
    let mut fitting = BTreeSet::new();
    let mut short = BTreeSet::new();
    let mut unsaid = BTreeSet::new();
    let ours = song.versions(&song.title);
    for (index, &link) in links.iter().enumerate() {
        let Some(id) = link.id.filter(|id| !id.is_nil()) else {
            continue;
        };
        if offered(index, id, link) {
            on.insert(id);
            let theirs = song.versions(&link.title);
            let agreed = if song.names_agree(&link.title) {
                compared(&ours, &theirs)
            } else {
                Agreement::Other
            };
            if agreed != Agreement::Same
                && theirs.is_subset(&ours)
                && song.names_agree(&link.title)
                && song.fits(link, true)
            {
                unsaid.insert(id);
            }
            match agreed {
                Agreement::Same if song.fits(link, near) => {
                    fitting.insert(id);
                }
                Agreement::IfAlone if song.fits(link, true) => {
                    short.insert(id);
                }
                _ => {}
            }
        }
    }
    // A title that leaves out "radio" or "edit" is that cut when the list
    // holds no other version of the song at this length.
    if fitting.is_empty()
        && short.len() == 1
        && recordings(links).all(|(id, link)| {
            short.contains(&id) || !song.fits(link, true) || base(&link.title) != base(&song.title)
        })
    {
        fitting = short;
    }
    // "Akustik" in the file's title can stand in the record's note alone.
    if fitting.is_empty()
        && unsaid.len() == 1
        && recordings(links).all(|(id, link)| {
            unsaid.contains(&id) || !song.fits(link, true) || base(&link.title) != base(&song.title)
        })
        && let Some(id) = unsaid.pop_first()
    {
        return Offer::Noted(id);
    }
    match (on.len(), fitting.len()) {
        (0, _) => Offer::Unlisted,
        (1, 1) => fitting.pop_first().map_or(Offer::Nothing, Offer::Only),
        (_, 2..) => Offer::Several(fitting.into_iter().collect()),
        _ => Offer::Nothing,
    }
}

/// Whether a text says explicit or clean, in words of its own.
fn advised(text: &str) -> (bool, bool) {
    let text = plain(text);
    let mut words = text.split(|c: char| !c.is_alphanumeric());
    words
        .by_ref()
        .fold((false, false), |(explicit, clean), word| {
            (explicit || word == "explicit", clean || word == "clean")
        })
}

/// The bracketed parts of a title or file name.
fn bracketed(text: &str) -> String {
    text.split(['(', '['])
        .skip(1)
        .filter_map(|part| Some(&part[..part.find([')', ']'])?]))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Reject a note that would change the version indicated by the offer.
pub fn accepts(
    song: &Song,
    note: &str,
    offer: &Offer,
    placed: bool,
    elsewhere: bool,
    count: usize,
) -> bool {
    let ours = song.versions(&song.title);
    let said = song.versions(note);
    if placed {
        return only_edit_differs(&ours, &said) || said.is_subset(&ours);
    }
    if matches!(offer, Offer::Noted(_)) {
        return compared(&ours, &said) == Agreement::Same;
    }
    (count == 1 && !elsewhere)
        || said
            .difference(&ours)
            .all(|word| word.rule() == Rule::Prefer || word.rule() == Rule::Cut && count == 1)
}
pub struct Version {
    pub id: Uuid,
    pub note: String,
}

pub fn chosen(
    found: &[Version],
    explicit: Option<bool>,
    editions: &[Vec<&Link>],
) -> Option<(Uuid, &'static str)> {
    let mut left: Vec<&Version> = found.iter().collect();
    if let Some(explicit) = explicit {
        // Records of the file's kind, or else those not of the other kind.
        let says = |version: &Version, explicit: bool| {
            let said = advised(&version.note);
            if explicit { said.0 } else { said.1 }
        };
        if left.iter().any(|v| says(v, explicit)) {
            left.retain(|v| says(v, explicit));
        } else if left.iter().any(|v| says(v, !explicit)) {
            left.retain(|v| !says(v, !explicit));
        }
        if let [only] = left.as_slice()
            && found.len() > 1
        {
            return Some((only.id, reason::ADVISORY));
        }
    }
    let mut counts: Vec<(usize, Uuid)> = left
        .iter()
        .map(|version| {
            let held = editions
                .iter()
                .filter(|list| recordings(list).any(|(id, _)| id == version.id))
                .count();
            (held, version.id)
        })
        .collect();
    counts.sort_by_key(|count| std::cmp::Reverse(count.0));
    match counts.as_slice() {
        [(_, id)] => Some((*id, reason::MOST_EDITIONS)),
        [(most, id), (next, _), ..] if most > next => Some((*id, reason::MOST_EDITIONS)),
        // The same song entered again for another edition. When one edition
        // holds two of them, or their notes differ, they are not the same.
        [_, _, ..] => {
            let same = left.windows(2).all(|pair| {
                advised(&pair[0].note) == advised(&pair[1].note)
                    && compared(&versions(&pair[0].note), &versions(&pair[1].note))
                        == Agreement::Same
            });
            let apart = editions.iter().all(|list| {
                let held: BTreeSet<Uuid> = recordings(list)
                    .map(|(id, _)| id)
                    .filter(|id| left.iter().any(|version| version.id == *id))
                    .collect();
                held.len() <= 1
            });
            let first = left.iter().map(|version| version.id).min();
            first
                .filter(|_| same && apart)
                .map(|id| (id, reason::SAME_SONG))
        }
        [] => None,
    }
}

pub fn contradicts(ids: &Claims, id: Uuid, links: &[&Link]) -> bool {
    let Some(code) = ids.get("isrc") else {
        return false;
    };
    let code = code.replace(['-', ' '], "");
    let listed: Vec<&String> = recordings(links)
        .filter(|(other, _)| *other == id)
        .filter_map(|(_, link)| link.ids.get("isrc"))
        .collect();
    !listed.is_empty()
        && !listed.iter().any(|codes| {
            codes
                .split([',', ';'])
                .any(|other| other.replace(['-', ' '], "").eq_ignore_ascii_case(&code))
        })
}

pub fn own_place(song: &Song, editions: &[Vec<&Link>]) -> Option<Uuid> {
    let number = song.number?;
    let ours = song.duration_ms.filter(|ms| *ms > 0)?;
    let found: BTreeSet<Uuid> = editions
        .iter()
        .flat_map(|list| recordings(list))
        .filter(|(_, link)| {
            !link.store
                && link.disc.unwrap_or(1) == song.disc.unwrap_or(1)
                && link.position == Some(number)
                && base(&link.title) == base(&song.title)
                && link
                    .duration_ms
                    .is_some_and(|ms| ours.abs_diff(ms) <= LISTED_MS)
                && only_edit_differs(&song.versions(&song.title), &song.versions(&link.title))
                && song.names_agree(&link.title)
        })
        .map(|(id, _)| id)
        .collect();
    let [id] = found.into_iter().collect::<Vec<_>>()[..] else {
        return None;
    };
    Some(id)
}

fn borne_out(folder: &Folder, links: &[&Link], editions: &[Vec<&Link>]) -> bool {
    if !evidence::album_ids(folder).is_empty() {
        return true;
    }
    let songs: Vec<_> = folder
        .files
        .iter()
        .map(|file| (&file.title, file.current.as_ref().map(|r| r.id)))
        .collect();
    supported(&songs, links, editions)
}
pub fn supported(
    songs: &[(&String, Option<Uuid>)],
    links: &[&Link],
    editions: &[Vec<&Link>],
) -> bool {
    let titles: BTreeSet<String> = recordings(links).map(|(_, l)| base(&l.title)).collect();
    let held: BTreeSet<Uuid> = recordings(links).map(|(id, _)| id).collect();
    let agree = songs
        .iter()
        .filter(|(title, id)| {
            titles.contains(&base(title)) || id.is_some_and(|id| held.contains(&id))
        })
        .count();
    if agree * 2 >= songs.len() {
        return true;
    }
    // A folder can hold more albums than the one it is named after. Then the
    // files hold every song of some edition.
    let ours: BTreeSet<String> = songs.iter().map(|(title, _)| key(title).0).collect();
    editions.iter().any(|list| {
        let mut tracks = 0;
        recordings(list).all(|(_, link)| {
            tracks += 1;
            std::iter::once(&link.title)
                .chain(link.aliases.iter())
                .any(|title| ours.contains(&key(title).0))
        }) && tracks >= WHOLE
    })
}

pub fn alone(file: &File) -> Option<Uuid> {
    let artist = file.artists.join(" & ");
    let ours = file.duration_ms.filter(|ms| *ms > 0)?;
    let wanted = key(&file.title);
    let mut fitting = file
        .candidates
        .iter()
        .filter(|hit| {
            !wanted.0.is_empty()
                && key(&hit.title) == wanted
                && evidence::leads(&artist, &hit.artists.join(" & "))
                && hit.duration_ms.is_some_and(|ms| same_cut(ours, ms))
        })
        .map(|hit| hit.id)
        .collect::<BTreeSet<_>>();
    if fitting.len() != 1 {
        return None;
    }
    fitting.pop_first().filter(|id| !file.rejected.contains(id))
}

/// Gather clean and explicit markings across alternate copies of a file.
#[derive(Default)]
pub struct Advisory {
    explicit: bool,
    clean: bool,
}
impl Advisory {
    pub fn title(&mut self, text: &str) {
        let (explicit, clean) = advised(&bracketed(text));
        self.explicit |= explicit;
        self.clean |= clean;
    }
    pub fn tag(&mut self, value: &str, itunes: bool) {
        let (explicit, clean) = advised(value);
        self.explicit |= explicit || itunes && matches!(value.trim(), "1" | "4");
        self.clean |= clean || itunes && value.trim() == "2";
    }
    pub fn result(self) -> Option<bool> {
        (self.explicit != self.clean).then_some(self.explicit)
    }
}
fn advisory(file: &File) -> Option<bool> {
    let mut rating = Advisory {
        explicit: file.explicit == Some(true),
        clean: file.explicit == Some(false),
    };
    rating.title(&file.title);
    rating.title(&file.stem);
    rating.result()
}

pub fn agreement(songs: &[(String, i64)], list: &[&Link]) -> (usize, usize, isize) {
    let mut listed: HashMap<String, Vec<i64>> = HashMap::new();
    let mut tracks = 0;
    for (_, link) in recordings(list) {
        tracks += 1;
        let titles: BTreeSet<_> = std::iter::once(&link.title)
            .chain(link.aliases.iter())
            .map(|title| key(title).0)
            .collect();
        for title in titles {
            let lengths = listed.entry(title).or_default();
            lengths.push(link.duration_ms.unwrap_or_default());
        }
    }
    let found: Vec<_> = songs
        .iter()
        .filter_map(|(title, length)| Some((*length, listed.get(title)?)))
        .collect();
    let close = found
        .iter()
        .filter(|(length, lengths)| lengths.iter().any(|l| same_cut(*l, *length)))
        .count();
    (close, found.len(), -tracks)
}

const LISTED_EDITIONS: usize = 8;
pub struct Lists<'a> {
    editions: Vec<Vec<&'a Link>>,
    links: Vec<&'a Link>,
    supported: bool,
}
impl<'a> Lists<'a> {
    pub fn new(folder: &Folder, record: &'a Candidate, choice: &crate::EditionChoice) -> Self {
        let selected = choice
            .id
            .filter(|_| matches!(choice.fit, "all" | "most"))
            .or_else(|| {
                if !record.is_group {
                    return Some(record.id);
                }
                folder
                    .ids
                    .get("musicbrainz_release")
                    .or_else(|| {
                        folder
                            .files
                            .iter()
                            .find_map(|file| file.ids.get("musicbrainz_release"))
                    })
                    .and_then(|id| id.parse().ok())
            });
        let mut wanted: Vec<_> = record.editions.iter().collect();
        if let Some(id) = selected
            && wanted.iter().any(|e| e.id == id)
        {
            wanted.retain(|e| e.id == id);
        }
        wanted.sort_by_key(|e| e.id);
        let mut editions: Vec<Vec<_>> = wanted
            .into_iter()
            .map(|e| e.songs.iter().collect())
            .collect();
        if editions.len() > LISTED_EDITIONS {
            let songs: Vec<_> = folder
                .files
                .iter()
                .map(|f| (key(&f.title).0, f.duration_ms.unwrap_or_default()))
                .collect();
            editions.sort_by_cached_key(|list| std::cmp::Reverse(agreement(&songs, list)));
            editions.truncate(LISTED_EDITIONS);
        }
        let links = editions.concat();
        let supported = borne_out(folder, &links, &editions);
        Self {
            editions,
            links,
            supported,
        }
    }
    pub fn song(&self, folder: &Folder, file: &File, taken: &HashMap<Uuid, Vec<&File>>) -> Answer {
        let song = Song {
            title: file.title.clone(),
            album_title: evidence::album_name(folder).into(),
            disc: file.disc,
            number: file.number,
            duration_ms: file.duration_ms,
        };
        let links = &self.links[..];
        let editions = &self.editions[..];
        let candidates = &file.candidates;
        let offer = match offered(&song, candidates, links) {
            Offer::Nothing | Offer::Unlisted => {
                titled(&song, links).map_or(Offer::Nothing, Offer::Only)
            }
            offer => offer,
        };
        let (offer, elsewhere) = match offer {
            Offer::Nothing | Offer::Unlisted => {
                match alone(file).or_else(|| storefront::without_notes(file)) {
                    Some(id) => (Offer::Only(id), true),
                    None => (Offer::Nothing, false),
                }
            }
            offer => (offer, false),
        };
        let (offer, placed) = match offer {
            Offer::Nothing | Offer::Unlisted => match own_place(&song, editions) {
                Some(id) => (Offer::Only(id), true),
                None => (Offer::Nothing, false),
            },
            offer => (offer, false),
        };
        let ids = match &offer {
            Offer::Nothing | Offer::Unlisted => {
                return if candidates.is_empty() {
                    Answer::none(reason::NOT_LISTED)
                } else {
                    Answer::review(reason::NOT_LISTED)
                };
            }
            Offer::Only(id) | Offer::Noted(id) => std::slice::from_ref(id),
            Offer::Several(ids) => ids.as_slice(),
        };
        if !elsewhere && !self.supported {
            return Answer::review(reason::ALBUM_NOT_BORNE_OUT);
        }

        let mut found = Vec::new();
        for &id in ids {
            let Some(read) = version(file, links, id) else {
                return Answer::review(reason::UNREAD);
            };
            if accepts(&song, &read.note, &offer, placed, elsewhere, ids.len()) {
                found.push(read)
            }
        }
        let choice = match offer {
            Offer::Several(_) => chosen(&found, advisory(file), editions),
            _ => {
                let rule = if placed {
                    reason::OWN_PLACE
                } else if elsewhere {
                    reason::ONLY_CANDIDATE
                } else {
                    reason::ALBUM_TRACK
                };
                found.first().map(|read| (read.id, rule))
            }
        };

        let Some((id, rule)) = choice else {
            return Answer::review(if found.is_empty() {
                reason::ANOTHER_VERSION
            } else {
                reason::SEVERAL_FIT
            });
        };
        let mut claims = file.ids.clone();
        if let Some(code) = evidence::recording_code(file) {
            claims.insert("isrc".into(), code);
        }
        if contradicts(&claims, id, links) {
            return Answer::review(reason::STORE_CODE_DIFFERS);
        }
        if file.rejected.contains(&id)
            || taken.get(&id).is_some_and(|others| {
                others.iter().any(|other| {
                    (other.disc, other.number) != (file.disc, file.number)
                        && !(other.title.to_lowercase() == file.title.to_lowercase()
                            && other
                                .duration_ms
                                .zip(file.duration_ms)
                                .is_some_and(|(a, b)| a.abs_diff(b) <= SAME_CUT_MS))
                })
            })
        {
            return Answer::review(reason::REFUSED_OR_TAKEN);
        }
        Answer::matched(id, rule)
    }
}

fn version(file: &File, links: &[&Link], id: Uuid) -> Option<Version> {
    let (title, note) = if let Some(r) = file.candidates.iter().find(|r| r.id == id) {
        (&r.title, &r.note)
    } else {
        let r = links.iter().find(|r| r.id == Some(id))?;
        (&r.title, &r.note)
    };
    Some(Version {
        id,
        note: format!("{note} ({title})"),
    })
}

pub mod tagged;
pub(super) use tagged::check;
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn duplicate_recordings_and_edition_votes() {
        let id = Uuid::from_u128(11);
        let other = Uuid::from_u128(12);
        let link = |id, ms, store| Link {
            id: Some(id),
            title: "Stone Lace".into(),
            duration_ms: ms,
            store,
            ..Default::default()
        };
        let song = Song {
            title: "Stone Lace".into(),
            duration_ms: Some(150_000),
            ..Default::default()
        };
        for (ms, store, answer) in [
            (Some(150_000), true, Some(id)),
            (Some(150_000), false, None),
            (Some(200_000), false, Some(id)),
            (None, false, Some(id)),
        ] {
            let one = link(id, Some(150_000), false);
            let two = link(other, ms, store);
            assert_eq!(titled(&song, &[&one, &two]), answer);
        }
        let a = link(id, None, false);
        let b = link(other, None, false);
        assert_eq!(titled(&song, &[&a]), Some(id));
        assert_eq!(titled(&song, &[&a, &b]), None);
        let same = [
            Version {
                id,
                note: "".into(),
            },
            Version {
                id: other,
                note: "".into(),
            },
        ];
        let split = vec![vec![&a], vec![&b]];
        assert_eq!(chosen(&same, None, &split), Some((id, "same_song")));
        assert_eq!(chosen(&same, None, &[vec![&a, &b]]), None);
        assert_eq!(
            chosen(&same, None, &[vec![&a, &b], vec![&b]]),
            Some((other, "most_editions"))
        );
        let clean = [
            Version {
                id,
                note: "clean".into(),
            },
            Version {
                id: other,
                note: "explicit".into(),
            },
        ];
        assert_eq!(chosen(&clean, None, &split), None);
        assert_eq!(chosen(&clean, Some(false), &split), Some((id, "advisory")));
    }
}
