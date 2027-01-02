use crate::scan::episode_number;
use regex::Captures;
use unicode_normalization::UnicodeNormalization;

use super::{Entry, Ids, LazyLock, Path, Regex, dated, name, pattern, stem};

static IDENTIFIER: LazyLock<Regex> = LazyLock::new(|| {
    pattern(r"(?i)[{\[](tmdb|imdb|anidb|tvdb|tvmaze)[-:= ](tt[0-9]+|[0-9]+)[}\]]")
});
static GROUP: LazyLock<Regex> = LazyLock::new(|| pattern(r"^(?:\[[^\]]+\]\s*)+"));
static AIRED: LazyLock<Regex> = LazyLock::new(|| {
    pattern(
        r"(?:^|[ ._(\[-])(?P<date>(?P<year>(?:19|20)[0-9]{2})(?P<first>[ ._-])(?P<month>[0-9]{2})(?P<second>[ ._-])(?P<day>[0-9]{2}))(?:[ ._)\]-]|$)",
    )
});

// Only a year-month-day date with one separator. Other orders are ambiguous.
fn air_date(c: &Captures<'_>) -> Option<chrono::NaiveDate> {
    if c["first"] != c["second"] {
        return None;
    }
    chrono::NaiveDate::from_ymd_opt(
        c["year"].parse().ok()?,
        c["month"].parse().ok()?,
        c["day"].parse().ok()?,
    )
}

/// An episode named by its air date, such as `Show - 2024-03-15 - Title`. The
/// words before the date must be the name of the series folder. The catalog
/// finds the season and episode in the saved episode lists. Anime series have
/// no lists, so their dated names stay unrecognized.
pub(super) fn aired(path: &Path, anime: bool) -> Option<(Entry, String, Option<i32>)> {
    if anime {
        return None;
    }
    let file = GROUP.replace(stem(path), "");
    let mut dates = AIRED.captures_iter(&file);
    let found = dates.next()?;
    if dates.next().is_some() {
        return None;
    }
    let date = air_date(&found)?;
    let before =
        file[..found.name("date")?.start()].trim_end_matches([' ', '.', '_', '-', '(', '[']);
    let (series, year) = dated(before);
    let file_title = clean(series);
    let (folder, folder_year) = super::named(super::series_folder(path)?);
    let title = clean(folder);
    if !file_title.is_empty() && !super::equal_title(&file_title, &title) {
        return None;
    }
    let entry = Entry {
        title,
        year: folder_year.or(year),
        season: path.parent().and_then(season_folder),
        aired: Some(date),
        ids: path_ids(path),
        ..Default::default()
    };
    Some((entry, file_title, year))
}

pub(super) fn path_ids(path: &Path) -> Ids {
    IDENTIFIER
        .captures_iter(&path.to_string_lossy())
        .map(|c| (c[1].to_ascii_lowercase(), c[2].to_ascii_lowercase()))
        .collect()
}

pub(super) fn clean(raw: &str) -> String {
    let value = GROUP.replace(raw, "");
    let value = IDENTIFIER.replace_all(&value, "");
    let value = value.trim_matches([' ', '.', '-', '_']);
    if value.contains(' ') {
        return value.to_owned();
    }
    value
        .replace("..", " .")
        .replace('_', " ")
        .split(' ')
        .map(|word| {
            if word.starts_with('.') {
                word.to_owned()
            } else {
                word.replace('.', " ")
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A name with `_` in place of spaces.
pub(super) fn spaced(file: &str) -> std::borrow::Cow<'_, str> {
    match file.contains(' ') {
        true => file.into(),
        false => file.replace('_', " ").into(),
    }
}

pub fn movie(path: &Path) -> Option<Entry> {
    static PART: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)(?:^|[ ._-])(?:cd|disc|disk|part)[ ._-]*([0-9]{1,2})$"));
    let file = &spaced(stem(path));
    let (base, year) = dated(file);
    let (parent, folder_year) = dated(name(path.parent()?));
    let use_folder = super::generic(base) && !super::generic(parent);
    let part = PART.captures(file).and_then(|c| c[1].parse().ok());
    Some(Entry {
        title: clean(if use_folder { parent } else { base }),
        year: year.or(folder_year),
        part,
        ids: path_ids(path),
        ..Default::default()
    })
}

/// The edition that a movie's file name gives it in words, such as `Extended`
/// or `Director's Cut`. A title may use the same words, so only the words after
/// the release year or after the folder's title count, and without either only
/// those in brackets or after a dash.
pub fn edition(path: &Path) -> Option<String> {
    static ASIDE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"\[[^\]]*\]|\([^)]*\)|\{[^}]*\}| - .*$"));

    let file = IDENTIFIER.replace_all(stem(path), "");
    let (before, year) = dated(&file);
    let folder = path.parent().map_or("", |folder| dated(name(folder)).0);
    let folder = folder.trim_end_matches([' ', '.', '_', '-', '(', '[']);
    let after_folder = (!folder.is_empty())
        .then(|| file.split_at_checked(folder.len()))
        .flatten()
        .filter(|(start, _)| start.eq_ignore_ascii_case(folder))
        .map(|(_, rest)| rest);
    let tail = if year.is_some() && !before.is_empty() {
        file[before.len()..].to_owned()
    } else if let Some(rest) = after_folder {
        rest.to_owned()
    } else {
        ASIDE
            .find_iter(&file)
            .map(|aside| aside.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    };
    crate::editions::library(&tail)
}

// A title that seems to name one season of a series.
static LATER_HINT: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)\bs[0-9]{1,2}\b|\bseason\b|\b[0-9]+(?:st|nd|rd|th)\b"));

fn numbers(text: &str) -> Option<Vec<i32>> {
    let found = crate::scan::NumberList::Library.expand(text)?;
    Some(found.into_iter().map(i32::from).collect())
}

static ALSO_ABSOLUTE: LazyLock<Regex> = LazyLock::new(|| pattern(r"^ - ([0-9]{3,4})\b"));

// `27-S01E28` names the season again. The list ends where another one begins.
fn within(list: &str, season: u16) -> String {
    static AGAIN: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)[ ._-]s([0-9]{1,4})e|-([0-9]{1,2})x"));
    let mut out = String::new();
    let mut from = 0;
    for c in AGAIN.captures_iter(list) {
        let (Some(all), Some(named)) = (c.get(0), c.get(1).or_else(|| c.get(2))) else {
            break;
        };
        out.push_str(&list[from..all.start()]);
        if episode_number(named.as_str()) != Some(season) {
            return out;
        }
        out.push_str(if all.as_str().starts_with('-') {
            "-e"
        } else {
            "e"
        });
        from = all.end();
    }
    out + &list[from..]
}

// Read the season and episode numbers of an SxxEyy or NxNN token.
fn seasoned(c: &Captures<'_>, file: &str, anime: bool, entry: &mut Entry) -> Option<usize> {
    let token = c.get(0)?;
    let season = c.get(1).or_else(|| c.get(2))?.as_str();
    entry.season = Some(i32::from(episode_number(season)?));
    entry.episodes = numbers(&within(&c[3], episode_number(season)?))?;
    if anime {
        entry.absolute = ALSO_ABSOLUTE
            .captures(&file[token.end()..])
            .and_then(|n| episode_number(&n[1]))
            .map(i32::from);
    }
    Some(token.start())
}

// A later season that ends a series name, such as `Title 2nd Season` or
// `Title S2`. Returns the name without it and the season number.
fn later_season(name: &str) -> Option<(&str, i32)> {
    static LATER: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)^(?P<series>.+?)[ ._-]+(?:(?P<nth>[2-9])(?:nd|rd|th) season|season 0?(?P<named>[2-9])|s0?(?P<short>[2-9]))$",
        )
    });
    let c = LATER.captures(name)?;
    let number = c
        .name("nth")
        .or_else(|| c.name("named"))
        .or_else(|| c.name("short"))?;
    Some((c.name("series")?.as_str(), number.as_str().parse().ok()?))
}

// `Title - 05` in an anime library counts from the start of the series, unless
// the folder or the series name gives a season. Returns the series name.
fn anime_dash<'a>(path: &Path, series: &'a str, number: i32, entry: &mut Entry) -> Option<&'a str> {
    static EXTRA: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)(?:^|[ ._-])(?:ova|oad|ncop|nced|specials?)$"));
    let folder = path.parent().and_then(season_folder);
    let (series, season) = match later_season(series) {
        _ if folder == Some(0) => (series, Some(0)),
        _ if EXTRA.is_match(series) => return None,
        Some((_, season)) if folder.is_some_and(|n| n != season) => return None,
        Some((base, season)) => (base, Some(season)),
        // In a later season folder the number can count from either start.
        None if folder.is_some_and(|n| n > 1) => return None,
        None => (series, None),
    };
    if season.is_some() {
        entry.season = season;
        entry.episodes = vec![number];
    } else {
        entry.absolute = Some(number);
    }
    Some(series)
}

// `Title/137.mkv`: an anime file named by its absolute number alone. The name
// must be only the number, directly in the series folder.
fn bare_absolute(path: &Path) -> Option<i32> {
    static BARE: LazyLock<Regex> = LazyLock::new(|| pattern(r"(?i)^([0-9]{2,4})(?:v[0-9]{1,2})?$"));
    let digits = BARE.captures(stem(path))?.get(1)?.as_str();
    let number = i32::from(episode_number(digits)?);
    let show = dated(super::series_folder(path)?).0;
    let direct = dated(name(path.parent()?)).0 == show;
    (direct
        && number > 0
        && !matches!(number, 264 | 265 | 266 | 480 | 576 | 720 | 1080 | 2160)
        && !(1900..=2099).contains(&number)
        && clean(show) != digits
        && later_season(show).is_none())
    .then_some(number)
}

/// The number of a directory that says nothing but its season, such as
/// `Season 1`, `S01`, `S2012`, `2. Staffel` or `Specials`.
pub(super) fn season_folder(path: &Path) -> Option<i32> {
    // The word for a season in the languages that Heya speaks, and near ones.
    const WORD: &str = "season|series|serie|série|sæson|saeson|säsong|sasong|sesong|staffel|saison|temporada|stagione|seizoen|sezon|sezona|sezóna|sezonul|évad|kausi|tuotantokausi|сезон|σεζόν|σεζον|κύκλος|シーズン|시즌";
    static FOLDER: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"(?i)^(?:(?:(?:{WORD})[ ._-]*|s[ ._-]?)(?P<last>[0-9]{{1,2}}|(?:19|20)[0-9]{{2}})|(?P<first>[0-9]{{1,2}})(?:\.|ª|º|a|e|ère|ème|st|nd|rd|th)?[ ._-]*(?:{WORD})|第(?P<counted>[0-9]{{1,2}})(?:季|期|シーズン))(?: *\((?:19|20)[0-9]{{2}}\))?$"
        ))
    });
    static SPECIALS: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?i)^(?:specials?|specialer|speciale|speciali|especiales|especiais|spéciaux)$")
    });
    // A Mac can keep a letter and its accent apart.
    let name: String = name(path).trim().nfc().collect();
    if SPECIALS.is_match(&name) {
        return Some(0);
    }
    let found = FOLDER.captures(&name)?;
    let number = ["last", "first", "counted"]
        .into_iter()
        .find_map(|group| found.name(group))?;
    number.as_str().parse().ok()
}

/// The word for an episode in the languages that Heya speaks, and near ones.
const EPISODE: &str = "episode|ep|épisode|e\u{301}pisode|episodio|episódio|epizoda|afsnit|avsnitt|avsnit|folge|aflevering|odcinek|jakso|capítulo|capitulo|puntata|bölüm|серия|эпизод|επεισόδιο";

/// A file in a season folder whose name starts with the number of its episode:
/// `E06`, `Episode 6 - Title`, `E06-E07`. Returns whether that is so. The
/// series is the folder above.
fn alone(file: &str, season: i32, anime: bool, entry: &mut Entry) -> bool {
    static ALONE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"(?i)^(?:(?:{EPISODE}|e)\.?[ -]?(?P<list>[0-9]{{1,3}}(?:(?:-|[ ._-]*e)[0-9]{{1,3}})*)|第(?P<counted>[0-9]{{1,3}})(?:話|话|集|화))(?:v[0-9]{{1,2}})?(?:[ ._-]+(?P<rest>.+))?$"
        ))
    });
    let Some(c) = ALONE.captures(file) else {
        return false;
    };
    let rest = c.name("rest").map_or("", |m| m.as_str());
    let list = c.name("list").or_else(|| c.name("counted"));
    let Some(found) = list.and_then(|m| numbers(m.as_str())) else {
        return false;
    };
    if special(rest) {
        return false;
    }
    entry.season = Some(season);
    entry.episodes = found;
    entry.from_start = anime && season > 1;
    true
}

// Words that mark a file as something other than a regular episode.
fn special(text: &str) -> bool {
    static WORD: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)\b(?:ova|oad|ona|specials?|ncop|nced|trailer|teaser|preview|movie|film|extra|sample|part|vol|volume|disc|cd|chapter|recap)\b",
        )
    });
    static CODE: LazyLock<Regex> = LazyLock::new(|| pattern(r"\b(?:OP|ED|SP|PV|CM)[0-9]*\b"));
    WORD.is_match(text) || CODE.is_match(text)
}

// Names without a plain SxxEyy, NxNN or anime `Title - 05` form. A wrong
// episode is worse than an unrecognized file, so each rule matches the whole
// name. Returns the part of the name that can hold the series title.
fn loose(path: &Path, anime: bool, entry: &mut Entry) -> Option<String> {
    // What may follow an episode number: an episode title or release tags.
    const TAIL: &str = r"(?: - (?P<title>[^0-9].*)| (?:[0-9]{3,4}p|web|webrip|bluray|bdrip|hdtv|dvdrip|remux|x26[45]|h26[45]|hevc|aac|flac|10bit|8bit|multi|proper|repack)\b.*)?$";
    static VERSIONED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)(?:^|[ ._-])(?:s([0-9]{1,3}|(?:19|20)[0-9]{2})[ ._-]*e|([0-9]{1,2})x)([0-9]{1,4}(?:(?:[ ._-]s[0-9]{1,4}e|-(?:[0-9]{1,2}x|[ex])?|[ex])[0-9]{1,4})*)(?:v[0-9]{1,2})?\b",
        )
    });
    static TOKEN: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)s[0-9]{1,4}[ ._-]*e[0-9]|(?:^|[ ._-])[0-9]{1,2}x[0-9]"));
    static DATE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?:19|20)[0-9]{2}[ ._-][0-9]{1,2}[ ._-][0-9]{1,2}|[0-9]{1,2}[ ._-][0-9]{1,2}[ ._-](?:19|20)[0-9]{2}",
        )
    });
    static TAG: LazyLock<Regex> = LazyLock::new(|| pattern(r"\s*(?:\[[^\]]*\]|\([^)]*\))\s*$"));
    static SPELLED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)^(?:(?P<series>.+?)(?: -)? )?season (?P<season>[0-9]{1,2}),?(?: -)? episode (?P<number>[0-9]{1,3})(?:v[0-9]{1,2})?(?P<rest> .*)?$",
        )
    });
    static MARKED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"(?i)^(?:(?P<series>.+?)(?: -)? )?(?:(?:{EPISODE})\.? ?(?P<number>[0-9]{{1,3}})|e(?P<short>[0-9]{{2,3}}))(?:v[0-9]{{1,2}})?{TAIL}"
        ))
    });
    static LEADING: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"^(?P<number>[0-9]{1,2})(?:v[0-9]{1,2})?(?:(?: - |\. )(?P<title>[^0-9].*))?$")
    });
    static DASHED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"(?i)^(?P<series>.+?) - (?P<number>[0-9]{{1,3}})(?:v[0-9]{{1,2}})?{TAIL}"
        ))
    });
    static SPACED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"(?i)^(?P<series>.+?) (?P<number>[0-9]{{1,3}})(?:v[0-9]{{1,2}})?{TAIL}"
        ))
    });
    static EXTRA_TITLE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)^(?:ova|oad|ona|special|ncop|nced|trailer|teaser|preview|sample|extra|recap)$",
        )
    });
    static DASHED_END: LazyLock<Regex> = LazyLock::new(|| pattern(r" -(?: [0-9]+)?$"));

    let mut file = GROUP.replace(stem(path), "").into_owned();
    if !file.contains(' ') {
        file = file.replace('_', " ");
    }
    let mut file = file.trim();
    if let Some(c) = VERSIONED.captures(file) {
        let start = seasoned(&c, file, anime, entry)?;
        return Some(file[..start].to_owned());
    }
    if TOKEN.is_match(file) || DATE.is_match(file) {
        return None;
    }
    let mut tags = String::new();
    while let Some(tag) = TAG.find(file) {
        tags.push_str(tag.as_str());
        file = &file[..tag.start()];
    }
    let folder = path.parent().and_then(season_folder);
    // Dots separate words only in a name without spaces. They stay in place
    // for bare numbers, where they can belong to a channel count or codec.
    let words = if file.contains(' ') {
        file.to_owned()
    } else {
        file.replace('.', " ")
    };

    if let Some(c) = SPELLED.captures(&words) {
        let series = c.name("series").map_or("", |m| m.as_str());
        let season = c["season"].parse().ok()?;
        let rest = c.name("rest").map_or("", |m| m.as_str()).trim_start();
        let lower = rest.to_ascii_lowercase();
        let more = lower
            .trim_start_matches(['-', ' '])
            .starts_with(|c: char| c.is_ascii_digit())
            || ["&", "+", "and ", "to "]
                .iter()
                .any(|word| lower.starts_with(word));
        if more || folder.is_some_and(|n| n != season) || special(series) || special(&tags) {
            return None;
        }
        entry.season = Some(season);
        entry.episodes = vec![c["number"].parse().ok()?];
        return Some(series.to_owned());
    }

    if let Some(season) = folder
        && !special(&tags)
        && alone(file, season, anime, entry)
    {
        return Some(String::new());
    }

    if anime
        && folder.is_none()
        && let Some(number) = bare_absolute(path)
    {
        entry.absolute = Some(number);
        return Some(String::new());
    }

    let marked = MARKED.captures(&words);
    let (c, explicit) = if let Some(c) = marked {
        (c, true)
    } else if let Some(c) = LEADING.captures(file) {
        folder?;
        (c, false)
    } else {
        (
            DASHED.captures(file).or_else(|| SPACED.captures(file))?,
            false,
        )
    };
    let digits = c.name("number").or_else(|| c.name("short"))?.as_str();
    let number: i32 = digits.parse().ok()?;
    let series = c.name("series").map_or("", |m| m.as_str());
    let title = c.name("title").map_or("", |m| m.as_str());
    let show = super::series_folder(path).map(|folder| super::named(folder).0);
    if number == 0
        || matches!(number, 264 | 265 | 266 | 480 | 576 | 720)
        || special(series)
        || special(&tags)
        || EXTRA_TITLE.is_match(title)
        || LATER_HINT.is_match(series)
        || DASHED_END.is_match(series)
    {
        return None;
    }
    let confirmed = show.is_some_and(|show| super::equal_title(show, series));
    let leading = c.name("series").is_none() && !explicit;
    if leading {
        // `24 - Pilot` under the series `24` starts with the title.
        let above = path.parent().and_then(Path::parent).map(name)?;
        let prefix: String = above.chars().take_while(char::is_ascii_digit).collect();
        if prefix.parse() == Ok(number) {
            return None;
        }
    }
    // A number after only a space can belong to the title, such as `Ben 10`.
    let dashed = file[..c.name("number").map_or(0, |m| m.start())].ends_with(" - ");
    if !explicit && !leading && !dashed {
        let padded = digits.len() == 2 && digits.starts_with('0');
        let whole = format!("{series} {digits}");
        if !(padded || digits.len() > 1 && confirmed)
            || show.is_some_and(|show| super::equal_title(show, &whole))
        {
            return None;
        }
    }
    if !leading && !dashed && series.ends_with(|c: char| c.is_ascii_digit()) && !confirmed {
        return None;
    }
    match folder {
        Some(season) if explicit || leading || !anime => {
            if !explicit && digits.len() > 2 {
                return None;
            }
            entry.season = Some(season);
            entry.episodes = vec![number];
            entry.from_start = anime && season > 1;
        }
        // In a later season of an anime, a trailing number can count from the
        // start of the season or of the series.
        None | Some(1) if anime => {
            if show.is_some_and(|show| LATER_HINT.is_match(show)) {
                return None;
            }
            entry.absolute = Some(number);
        }
        _ => return None,
    }
    Some(series.to_owned())
}

/// An episode by the name and the folder of its file. The rules of a library
/// come first. What they do not know is read as the name of a release. `open`
/// also takes a number whose start is not clear, see [`Entry::from_start`].
pub fn episode(path: &Path, anime: bool, open: bool) -> Option<(Entry, String, Option<i32>)> {
    let (mut entry, raw, marked) = filed(path, anime)
        .or_else(|| released(path, anime, open).map(|(e, raw)| (e, raw, false)))?;
    let (series, year) = dated(&raw);
    let file_title = clean(series);
    entry.title = file_title.clone();
    entry.year = year;
    if let Some(folder) = super::series_folder(path) {
        let (prefix, folder_year) = super::named(folder);
        let folder_title = clean(prefix);
        // A folder of a later season carries that season's name and year.
        let later = marked && later_season(&folder_title).is_some();
        if !later
            && (folder_year.is_some()
                || super::generic(&entry.title)
                || super::equal_title(&entry.title, &folder_title))
        {
            entry.title = folder_title;
            entry.year = folder_year.or(entry.year);
        }
    }
    Some((entry, file_title, year))
}

/// The number that stands right behind `first` and ends a range. Both have to
/// be written alike, so that `03-2019` is none.
fn range_end(first: &str, last: Option<regex::Match<'_>>) -> Option<i32> {
    let last = last?.as_str();
    let (from, to) = (episode_number(first)?, episode_number(last)?);
    (last.len() == first.len() && (from + 1..=from.saturating_add(100)).contains(&to))
        .then(|| i32::from(to))
}

/// What the name of a release says about a file whose name follows none of the
/// rules in [`filed`]. Returns the part that holds the title as well.
fn released(path: &Path, anime: bool, open: bool) -> Option<(Entry, String)> {
    static NAMED: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)s[0-9]{1,4}[ ._-]{0,3}ep?[ ._]?[0-9]|(?:^|[ ._-])[0-9]{1,2}x[0-9]|season[ ._][0-9]{1,2}[ ._-]+ep",
        )
    });
    // A letter, a dash or a bracket makes a number that of an episode.
    static MARK: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)(?:(?P<letter>(?:^|[ ._\[(-])(?:e|ep|episode)[ ._]*)|[ ._]-[ ._]*|\[)(?P<number>[0-9]{1,4})(?:v[0-9]{1,2})?(?:[ ._\])~-]|$)",
        )
    });
    let file = stem(path);
    let kind = match anime {
        true => crate::Kind::Anime,
        false => crate::Kind::Series,
    };
    let read = crate::read(file, kind);
    if read.piece.is_some() || read.aired.is_some() || read.seasons.len() > 1 {
        return None;
    }
    let raw = match read.year {
        Some(year) => format!("{} ({year})", read.title),
        None => read.title.clone(),
    };
    let folder = path.parent().and_then(season_folder);
    let mut entry = Entry {
        ids: path_ids(path),
        ..Default::default()
    };
    let all = |numbers: &[u16]| numbers.iter().map(|n| i32::from(*n)).collect::<Vec<_>>();
    if let [season] = read.seasons[..] {
        let season = i32::from(season);
        let named = NAMED.is_match(file);
        if read.episodes.is_empty()
            || read.episodes.len() > 100
            || !named && (folder.is_some_and(|n| n != season) || special(file))
        {
            return None;
        }
        // `Title (Season 2) - 29` can count from the start as well.
        entry.from_start = anime && season > 1 && !named;
        if entry.from_start && !open {
            return None;
        }
        entry.season = Some(season);
        entry.episodes = all(&read.episodes);
        return Some((entry, raw));
    }
    let number = *read.absolute.first()?;
    let show = super::series_folder(path).map(|folder| super::named(folder).0);
    if number == 0
        || read.absolute.len() > 100
        || matches!(number, 264 | 265 | 266 | 480 | 576 | 720 | 1080 | 2160)
        || (1900..2100).contains(&number)
        || special(file)
        || LATER_HINT.is_match(&read.title)
    {
        return None;
    }
    let marks = MARK
        .captures_iter(file)
        .filter(|c| episode_number(&c["number"]) == Some(number));
    let (mut marked, mut letter) = (false, false);
    for mark in marks {
        marked = true;
        letter |= mark.name("letter").is_some();
    }
    // A number behind a space alone can belong to the title: `Ben 10`.
    let whole = format!("{} {number}", read.title);
    if !marked
        && !show.is_some_and(|show| {
            super::equal_title(show, &read.title) && !super::equal_title(show, &whole)
        })
    {
        return None;
    }
    match folder {
        Some(season) if !anime || letter || season != 1 => {
            let unclear = anime && season > 1;
            if !letter && (number > 99 && !anime || unclear && !open) {
                return None;
            }
            entry.season = Some(season);
            entry.episodes = all(&read.absolute);
            entry.from_start = unclear;
        }
        None if !anime && !open => return None,
        _ => {
            if show.is_some_and(|show| LATER_HINT.is_match(show)) {
                return None;
            }
            entry.absolute = Some(i32::from(number));
            entry.absolute_end = read.absolute[1..].last().map(|n| i32::from(*n));
        }
    }
    Some((entry, raw))
}

/// By the rules for the names in a library. Returns the part that holds the
/// title, and whether the season came from a mark such as `Title S2 - 05`.
fn filed(path: &Path, anime: bool) -> Option<(Entry, String, bool)> {
    static SEASON: LazyLock<Regex> = LazyLock::new(|| {
        pattern(
            r"(?i)(?:^|[ ._-])(?:s([0-9]{1,3}|(?:19|20)[0-9]{2})[ ._-]*e|([0-9]{1,2})x)([0-9]{1,4}(?:(?:[ ._-]s[0-9]{1,4}e|-(?:[0-9]{1,2}x|[ex])?|[ex])[0-9]{1,4})*)\b",
        )
    });
    // `Title - 03-04` holds both.
    static ABSOLUTE: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?i)^(.+?)\s+-\s+([0-9]{1,4})(?:v[0-9]+)?(?:-([0-9]{1,4})(?:v[0-9]+)?)?\b")
    });
    let file = stem(path);
    let mut entry = Entry {
        ids: path_ids(path),
        ..Default::default()
    };
    // The season came from a marker in the name, such as `Title S2 - 05`.
    let mut marked = false;
    let raw = if let Some(c) = SEASON.captures(file) {
        let start = seasoned(&c, file, anime, &mut entry)?;
        file[..start].to_owned()
    } else if let Some(c) = anime
        .then(|| ABSOLUTE.captures(file))
        .flatten()
        // `Title - 2026.12.20` is a date, not episode 2026.
        .filter(|c| {
            let number = c.get(2).map_or(0, |m| m.start());
            !AIRED.captures_iter(file).any(|date| {
                date.name("date").is_some_and(|m| m.start() == number) && air_date(&date).is_some()
            })
        })
    {
        let series = c.get(1)?.as_str();
        let number = i32::from(episode_number(&c[2])?);
        let raw = anime_dash(path, series, number, &mut entry)?;
        if let Some(end) = range_end(&c[2], c.get(3)) {
            match entry.absolute {
                Some(_) => entry.absolute_end = Some(end),
                None => entry.episodes = (number..=end).collect(),
            }
        }
        marked = entry.season.is_some_and(|season| season > 0);
        raw.to_owned()
    } else {
        loose(path, anime, &mut entry)?
    };
    Some((entry, raw, marked))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn season_zero_ranges_and_absolute_orders() {
        for (file, season, episodes, absolute) in [
            ("Pilot.S00E01.mkv", Some(0), vec![1], None),
            ("Quiet Buoys - S01E01E02.mkv", Some(1), vec![1, 2], None),
            ("Shorelock.S01E01-E03.mkv", Some(1), vec![1, 2, 3], None),
            ("Shorelock.S01E01-03.mkv", Some(1), vec![1, 2, 3], None),
            ("Shorelock.S01E01E02E03.mkv", Some(1), vec![1, 2, 3], None),
            ("Series.2x08-09.mkv", Some(2), vec![8, 9], None),
            (
                "86 Silver Buoys - S01E03 - 003.mkv",
                Some(1),
                vec![3],
                Some(3),
            ),
            (
                "[Group] Kumora 2 - 24v2 [1080p].mkv",
                None,
                vec![],
                Some(24),
            ),
        ] {
            let (e, _, _) = episode(Path::new(file), true, false).unwrap();
            assert_eq!(
                (e.season, e.episodes, e.absolute),
                (season, episodes, absolute),
                "{file}"
            );
        }
        for file in [
            "Show.S01E05-01.mkv",
            "Show.S01E01-E9000.mkv",
            "Show.1920x1080.mkv",
        ] {
            assert!(episode(Path::new(file), false, true).is_none());
        }
    }

    #[test]
    fn files_and_releases_agree_on_episode_tokens() {
        for name in ["Quay.S02E08-E09.mkv", "Quay.2x08-09.mkv"] {
            let file = episode(Path::new(name), false, false).unwrap().0;
            let release = crate::read(name, crate::Kind::Series);
            assert_eq!(file.season, Some(2));
            assert_eq!(release.seasons, [2]);
            assert_eq!(file.episodes, [8, 9]);
            assert_eq!(release.episodes, [8, 9]);
        }
        let name = "Silver Buoys - 0137v2.mkv";
        let file = episode(Path::new(name), true, false).unwrap().0;
        let release = crate::read(name, crate::Kind::Anime);
        assert_eq!(file.absolute, Some(137));
        assert_eq!(release.absolute, [137]);
        assert_eq!(release.version, 2);
    }

    #[test]
    fn a_library_keeps_the_extra_absolute_number_for_anime_placement() {
        let name = "86 Silver Buoys - S01E03 - 003.mkv";
        let file = episode(Path::new(name), true, false).unwrap().0;
        let release = crate::read(name, crate::Kind::Anime);
        assert_eq!(file.episodes, [3]);
        assert_eq!(release.episodes, [3]);
        assert_eq!(file.absolute, Some(3));
        // A release identifies the episode once, using its explicit season.
        assert!(release.absolute.is_empty());
    }

    #[test]
    fn years_in_titles_are_not_the_release_year() {
        let film = movie(Path::new("Tide Keeper 2049 (2017) {imdb-tt0000000}.mkv")).unwrap();
        assert_eq!(
            (film.title.as_str(), film.year),
            ("Tide Keeper 2049", Some(2017))
        );
        assert_eq!(film.ids["imdb"], "tt0000000");
    }
}
