//! Finds the number of an episode, of a season, or the day it was shown.
use crate::{Date, Piece, pattern};
use regex::{Captures, Regex};
use std::sync::LazyLock;

#[derive(Debug, Default)]
pub struct Found {
    pub start: usize,
    pub end: usize,
    pub seasons: Vec<u16>,
    pub episodes: Vec<u16>,
    pub absolute: Vec<u16>,
    pub aired: Option<Date>,
    pub piece: Option<Piece>,
    pub version: u8,
}

/// `03`, `03E04`, `03-05`, `03-E05`: all numbers that this means.
fn numbers(text: &str) -> Vec<u16> {
    crate::scan::NumberList::Release
        .expand(text)
        .unwrap_or_default()
}

fn placed(found: &Captures<'_>) -> Found {
    let all = found.get(0).expect("the whole match");
    let start = all.start() + all.as_str().len() - all.as_str().trim_start().len();
    let version = found.name("version").and_then(|v| v.as_str().parse().ok());
    Found {
        start,
        end: all.end(),
        version: version.unwrap_or(1),
        ..Default::default()
    }
}

fn part(found: &Captures<'_>, name: &str) -> Vec<u16> {
    found.name(name).map_or(Vec::new(), |n| numbers(n.as_str()))
}

/// Season and episode, in each of the ways to write them.
fn seasoned(flat: &str) -> Option<Found> {
    static WAYS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            // S01E02, S01E02E03, S01E02-E04, S01E02-04, S01E02+E03, S01 E02, S2024E05.
            // A number behind ` - ` begins the title, as in `S01E02 - 24 Hours`.
            r"(?i)(?:^|[ -])s(?P<season>\d{1,4})[ -]{0,3}(?:e|ep)(?P<episode>\d{1,4}(?:(?: ?- ?(?:s\d{1,4})?e|-| ?(?:[&+] ?)?(?:s\d{1,4})?e| & )\d{1,4}| - \d{3,4}(?:-\d{3,4})?)*)(?P<half>[ab])?(?:v(?P<version>\d))?(?:[ -]|$)",
            // 1x02, 1x02-03
            r"(?i)(?:^|[ -])(?P<season>\d{1,2})x(?P<episode>\d{2,3}(?:(?:-?x|-|[ -]\d{1,2}x)\d{2,3})*)(?:v(?P<version>\d))?(?:[ -]|$)",
            // S01E021080p, where somebody lost a dot
            r"(?i)(?:^|[ -])s(?P<season>\d{2})e(?P<episode>\d{2})(?P<lines>(?:480|576|720|1080|2160)p)(?:[ -]|$)",
            // Season 1 Episode 2
            r"(?i)(?:^|[ -])season (?P<season>\d{1,2}) (?:- )?(?:episodes?|ep) ?(?P<episode>\d{1,3}(?:(?:-| & | and )\d{1,3})*)(?:[ -]|$)",
        ]
        .map(pattern)
        .into()
    });
    WAYS.iter().find_map(|way| {
        let found = way.captures(flat)?;
        let episodes = found["episode"].to_ascii_lowercase();
        // `E01-S01E02` names the season again.
        static AGAIN: LazyLock<Regex> = LazyLock::new(|| pattern(r"s\d{1,4}e|([ -])\d{1,2}x"));
        // `E34-E35-S05E06`: what another season adds is left out.
        static OTHER: LazyLock<Regex> = LazyLock::new(|| pattern(r" ?[-&+]? ?s(\d{1,4})e"));
        let other = OTHER
            .captures_iter(&episodes)
            .find(|c| numbers(&c[1]) != numbers(&found["season"]))
            .and_then(|c| c.get(0));
        let episodes = match other {
            Some(other) => episodes[..other.start()].to_owned(),
            None => episodes,
        };
        // `S04E03 - 039` adds the number that counts from the start, and
        // `S04E03-E05 - 039-041` does so for several.
        static BOTH: LazyLock<Regex> =
            LazyLock::new(|| pattern(r"^(\d{2}|\d{2,3}(?:-?e\d{2,3})+) - \d{3,4}(?:-\d{3,4})?$"));
        let episodes = match BOTH.captures(&episodes) {
            Some(both) => numbers(&both[1]),
            None => numbers(&AGAIN.replace_all(&episodes, "${1}e")),
        };
        // `E21 E2` is one episode, as no file goes back.
        let forward = episodes.windows(2).position(|w| w[1] < w[0]);
        let episodes = episodes[..forward.map_or(episodes.len(), |at| at + 1)].to_vec();
        let half = match episodes == [0] {
            true => Some(Piece::Special),
            false => found.name("half").map(|_| Piece::HalfEpisode),
        };
        let place = placed(&found);
        Some(Found {
            seasons: part(&found, "season"),
            episodes,
            piece: half,
            end: found.name("lines").map_or(place.end, |l| l.start()),
            ..place
        })
    })
}

fn whole_seasons(flat: &str) -> Option<Found> {
    static WAYS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            r"(?i)(?:^|[ -])s(?P<season>\d{1,4}(?:(?: ?- ?s?|[ +]+s)\d{1,2})*)(?:[ -]|$)",
            r"(?i)(?:^|[ -])(?:the )?(?:complete )?(?:seasons?|series) (?P<season>\d{1,2}(?:(?: ?- ?| ?\+ ?| to | & )\d{1,2})*)(?:[ -+]|$)",
            r"(?i)(?:^|[ -])(?P<season>\d{1,2})(?:st|nd|rd|th) season(?:[ -]|$)",
        ]
        .map(pattern)
        .into()
    });
    WAYS.iter().find_map(|way| {
        let found = way.captures(flat)?;
        let named = found["season"].to_ascii_lowercase();
        let seasons = numbers(&named.replace("to", "-").replace('s', ""));
        let place = placed(&found);
        let good = !flat[..place.start].trim().is_empty() && !seasons.is_empty();
        static LESS: LazyLock<Regex> = LazyLock::new(|| {
            pattern(r"(?i)^[ -]*(?:(?:part|vol|volume) ?\d|(?P<extras>extras|bonus|featurettes)\b|(?P<special>specials?)\b)")
        });
        let less = LESS.captures(&flat[place.end..]);
        let piece = less.map(|l| match (l.name("extras"), l.name("special")) {
            (Some(_), _) => Piece::Extras,
            (_, Some(_)) => Piece::Special,
            _ => Piece::PartOfSeason,
        });
        good.then_some(Found {
            seasons,
            piece,
            ..place
        })
    })
}

fn aired(flat: &str) -> Option<Found> {
    static WAYS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            r"(?:^|[ -])(?P<year>(?:19|20)\d\d)[ -](?P<month>\d\d)[ -](?P<day>\d\d)(?:[ -]|$)",
            r"(?:^|[ -])(?P<day>\d\d)[ -](?P<month>\d\d)[ -](?P<year>(?:19|20)\d\d)(?:[ -]|$)",
        ]
        .map(pattern)
        .into()
    });
    WAYS.iter().find_map(|way| {
        let found = way.captures(flat)?;
        let date = Date {
            year: found["year"].parse().ok()?,
            month: found["month"].parse().ok()?,
            day: found["day"].parse().ok()?,
        };
        // Swapped, when the month cannot be one.
        let date = match date.month > 12 && date.day <= 12 {
            true => Date {
                month: date.day,
                day: date.month,
                ..date
            },
            false => date,
        };
        let real = (1..=12).contains(&date.month) && (1..=31).contains(&date.day);
        real.then(|| Found {
            aired: Some(date),
            ..placed(&found)
        })
    })
}

/// `Title - 12`, `Title - 12v2`, `Title 01-12`: a number that counts from the
/// start, or within the season that the title names.
fn counted(flat: &str, technical: usize) -> Option<Found> {
    static WAYS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
        [
            r"(?i) - (?:e|ep|episode )?(?P<number>\d{1,4}(?: ?[-~] ?\d{1,4})?)(?:v(?P<version>\d))?(?:[ -]|$)",
            r"(?i) (?:e|ep|episode )(?P<number>\d{1,4}(?: ?[-~] ?e?\d{1,4})?)(?:v(?P<version>\d))?(?:[ -]|$)",
            r"(?i) (?P<number>\d{2,4}(?: ?[-~] ?\d{2,4})?)(?:v(?P<version>\d))?(?:[ -]|$)",
            // Title-12
            r"(?i)[^\d -]-(?P<glued>)(?P<number>\d{2,3}(?:-\d{2,3})?)(?:v(?P<version>\d))?(?: |$)",
        ]
        .map(pattern)
        .into()
    });
    let front = &flat[..technical];
    let found = WAYS.iter().find_map(|way| {
        let all = way.captures_iter(front);
        let good = |c: &Captures<'_>| {
            let first = numbers(&c["number"]).first().copied().unwrap_or(0);
            !(1900..2100).contains(&first)
        };
        all.filter(good).last()
    })?;
    let mut place = placed(&found);
    place.start = found.name("glued").map_or(place.start, |g| g.start());
    let numbers = numbers(&found["number"]);
    let season = whole_seasons(&flat[..place.start]).filter(|s| s.seasons.len() == 1);
    match season {
        Some(season) => Some(Found {
            start: season.start,
            seasons: season.seasons,
            episodes: numbers,
            ..place
        }),
        None => Some(Found {
            absolute: numbers,
            ..place
        }),
    }
}

/// An episode without a season, as short series have it: `Title E03`.
fn alone(flat: &str) -> Option<Found> {
    static WAY: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)(?:^|[ -])(?:e|ep ?|episode |part )(?P<number>\d{1,3}(?:(?:-e?|e)\d{1,3})*)(?:[ -]|$)",
        )
    });
    let found = WAY.captures(flat)?;
    let place = placed(&found);
    (!flat[..place.start].trim().is_empty()).then(|| Found {
        absolute: numbers(&found["number"]),
        ..place
    })
}

/// `Title 1080p E03`: only with the letter, since the title has ended.
fn marked(flat: &str) -> Option<Found> {
    static WAY: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?:^|[ -])E(?P<number>\d{2,3})(?:[ -]|$)"));
    let found = WAY.captures(flat)?;
    Some(Found {
        absolute: numbers(&found["number"]),
        ..placed(&found)
    })
}

pub fn find(flat: &str, technical: usize, anime: bool) -> Option<Found> {
    let mut found = seasoned(flat).or_else(|| aired(flat));
    // Seen, but not to be understood.
    if found
        .as_ref()
        .is_some_and(|f| f.aired.is_none() && f.episodes.is_empty())
    {
        return None;
    }
    if anime {
        found = found.or_else(|| counted(flat, technical));
    }
    found
        .or_else(|| whole_seasons(flat))
        .or_else(|| alone(&flat[..technical]))
        .or_else(|| marked(flat))
}
