//! Says which episodes of a known series a release holds. Series are counted
//! in several ways: by the discs, by the people who name releases, and from
//! the first episode on. Where the ways differ, the episode's title in the
//! name decides, and what stays open is not called certain.
use crate::{Date, Piece, Release, fold};

/// What the title in the name means. Anime often have a name for each season.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Means {
    #[default]
    Series,
    Season(u16),
    /// More or other than the series' own title, and nobody knows what.
    Unclear,
}

/// How a number was counted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Order {
    /// The people who name releases.
    Scene,
    Tvdb,
    /// The catalogue's own seasons.
    Own,
    AniDb,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub order: Order,
    pub season: u16,
    pub number: u16,
    /// From the first episode on.
    pub absolute: Option<u16>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Episode {
    pub title: String,
    pub aired: Option<Date>,
    pub places: Vec<Place>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Doubt {
    /// Two ways to count lead to different episodes.
    Orders,
    /// Shown on the same day.
    SameDay,
    /// The title can name a season of its own.
    Title,
    /// The season has fewer episodes than the name says.
    Missing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placed {
    /// Places in the list of episodes, in its order.
    pub episodes: Vec<usize>,
    /// Without a doubt it can be filed by itself.
    pub doubt: Option<Doubt>,
}

const ORDERS: [Order; 3] = [Order::Scene, Order::Tvdb, Order::Own];

impl Episode {
    fn at(&self, order: Order, season: u16, number: u16) -> bool {
        let here = |p: &Place| p.order == order && p.season == season && p.number == number;
        self.places.iter().any(here)
    }

    fn in_season(&self, order: Order, season: u16) -> bool {
        let here = |p: &Place| p.order == order && p.season == season;
        self.places.iter().any(here)
    }

    fn counted(&self, order: Order, number: u16) -> bool {
        let here = |p: &Place| p.order == order && p.season > 0 && p.absolute == Some(number);
        self.places.iter().any(here)
    }

    fn special(&self) -> bool {
        self.in_season(Order::Tvdb, 0)
            || self.in_season(Order::Own, 0) && !self.places.iter().any(|p| p.season > 0)
    }
}

/// How well the words behind the number fit the title of an episode, out of 100.
fn likeness(words: &str, title: &str) -> usize {
    let split = |text: &str| -> Vec<String> {
        let all = text.split(|c: char| !c.is_alphanumeric() && c != '\'');
        all.map(fold).filter(|w| !w.is_empty()).collect()
    };
    let (words, title) = (split(words), split(title));
    if words.is_empty() || title.is_empty() {
        return 0;
    }
    let shared = title.iter().filter(|w| words.contains(w)).count();
    200 * shared / (words.len() + title.len())
}

/// The episode whose title stands in the name, if it is clearly one.
fn by_title(about: &str, episodes: &[Episode], among: impl Fn(&Episode) -> bool) -> Option<usize> {
    let mut best: Vec<(usize, usize)> = episodes
        .iter()
        .enumerate()
        .filter(|(_, e)| among(e))
        .map(|(at, e)| (likeness(about, &e.title), at))
        .collect();
    best.sort_by_key(|b| std::cmp::Reverse(b.0));
    let first = *best.first()?;
    let next = best.get(1).map_or(0, |b| b.0);
    (first.0 >= 75 && first.0 >= next + 15).then_some(first.1)
}

/// Several ways to count, with the episodes that each leads to.
struct Ways(Vec<Vec<usize>>);

impl Ways {
    fn add(&mut self, mut found: Vec<usize>) {
        found.sort_unstable();
        found.dedup();
        if !found.is_empty() && !self.0.contains(&found) {
            self.0.push(found);
        }
    }

    /// The first way counts, unless the title in the name speaks for another.
    fn decide(mut self, release: &Release, episodes: &[Episode]) -> Option<Placed> {
        if self.0.len() < 2 {
            let episodes = self.0.pop()?;
            return Some(Placed {
                episodes,
                doubt: None,
            });
        }
        let fit = |way: &Vec<usize>| {
            let titles: Vec<&str> = way.iter().map(|at| episodes[*at].title.as_str()).collect();
            likeness(&release.about, &titles.join(" "))
        };
        let fits: Vec<usize> = self.0.iter().map(fit).collect();
        let best = (0..fits.len()).max_by_key(|at| (fits[*at], std::cmp::Reverse(*at)))?;
        let rest = fits.iter().enumerate().filter(|(at, _)| *at != best);
        let next = rest.map(|(_, f)| *f).max().unwrap_or(0);
        let clear = fits[best] >= 50 && fits[best] >= next + 20;
        let episodes = self.0.swap_remove(if clear { best } else { 0 });
        Some(Placed {
            episodes,
            doubt: (!clear).then_some(Doubt::Orders),
        })
    }
}

pub fn place(release: &Release, episodes: &[Episode], title: Means) -> Option<Placed> {
    if release.piece == Some(Piece::Extras) {
        return None;
    }
    if release.piece == Some(Piece::Between) {
        let at = by_title(&release.about, episodes, Episode::special)?;
        return Some(Placed {
            episodes: vec![at],
            doubt: None,
        });
    }
    if release.piece == Some(Piece::Special) {
        return special(release, episodes);
    }
    if let Some(day) = release.aired {
        return aired(day, release, episodes);
    }
    if !release.absolute.is_empty() {
        return absolute(release, episodes, title);
    }
    if release.seasons.is_empty() {
        return None;
    }
    if release.episodes.is_empty() {
        return seasons(release, episodes);
    }
    // `Second Season S01E05` names the season twice, and the title is right.
    let named = match (title, *release.seasons.first()?) {
        (Means::Season(season), 1) => season,
        (_, named) => named,
    };
    let find = |order: Order| -> Option<Vec<usize>> {
        let one = |number: &u16| -> Option<Vec<usize>> {
            // One number of a release can hold two episodes of the catalogue.
            let all = episodes.iter().enumerate();
            let found: Vec<usize> = all
                .filter(|(_, e)| e.at(order, named, *number))
                .map(|(at, _)| at)
                .collect();
            (!found.is_empty()).then_some(found)
        };
        let all: Option<Vec<_>> = release.episodes.iter().map(one).collect();
        Some(all?.concat())
    };
    let mut ways = Ways(Vec::new());
    for order in ORDERS {
        // A list of the scene has only the seasons in which it differs.
        ways.add(find(order).unwrap_or_default());
    }
    if ways.0.is_empty() {
        // `Season 3 - 54` counts from the start of the series.
        for order in ORDERS {
            let number = |n: &u16| {
                let all = episodes.iter().enumerate();
                let mut all = all.filter(|(_, e)| {
                    e.counted(order, *n) && ORDERS.iter().any(|o| e.in_season(*o, named))
                });
                all.next().map(|(at, _)| at)
            };
            let all: Option<Vec<usize>> = release.episodes.iter().map(number).collect();
            ways.add(all.unwrap_or_default());
        }
    }
    if ways.0.is_empty() {
        let part = release.episodes.iter().filter_map(|n| {
            let mut all = episodes.iter();
            all.position(|e| ORDERS.iter().any(|o| e.at(*o, named, *n)))
        });
        let part: Vec<usize> = part.collect();
        return (!part.is_empty()).then_some(Placed {
            episodes: part,
            doubt: Some(Doubt::Missing),
        });
    }
    ways.decide(release, episodes)
}

fn seasons(release: &Release, episodes: &[Episode]) -> Option<Placed> {
    let mut ways = Ways(Vec::new());
    for order in ORDERS {
        let within = |e: &Episode| release.seasons.iter().any(|s| e.in_season(order, *s));
        let full = release
            .seasons
            .iter()
            .all(|s| episodes.iter().any(|e| e.in_season(order, *s)));
        if full {
            let all = episodes.iter().enumerate();
            ways.add(all.filter(|(_, e)| within(e)).map(|(at, _)| at).collect());
        }
    }
    ways.decide(release, episodes)
}

fn special(release: &Release, episodes: &[Episode]) -> Option<Placed> {
    let season = *release.seasons.first()?;
    if let Some(number) = release.episodes.first()
        && (season == 0 || *number > 0)
    {
        let found = ORDERS.iter().find_map(|o| {
            let mut all = episodes.iter();
            all.position(|e| e.at(*o, season, *number))
        });
        if let Some(at) = found {
            return Some(Placed {
                episodes: vec![at],
                doubt: None,
            });
        }
    }
    // The number means nothing, so only the title counts.
    let at = by_title(&release.about, episodes, Episode::special)
        .or_else(|| by_title(&release.about, episodes, |_| true))?;
    Some(Placed {
        episodes: vec![at],
        doubt: None,
    })
}

fn aired(day: Date, release: &Release, episodes: &[Episode]) -> Option<Placed> {
    let on: Vec<usize> = (0..episodes.len())
        .filter(|at| episodes[*at].aired == Some(day))
        .collect();
    if on.len() > 1 {
        let named = by_title(&release.about, episodes, |e| e.aired == Some(day));
        return Some(Placed {
            doubt: named.is_none().then_some(Doubt::SameDay),
            episodes: named.map_or(on, |at| vec![at]),
        });
    }
    (!on.is_empty()).then_some(Placed {
        episodes: on,
        doubt: None,
    })
}

fn absolute(release: &Release, episodes: &[Episode], title: Means) -> Option<Placed> {
    let mut ways = Ways(Vec::new());
    let all = |find: &dyn Fn(u16, &Episode) -> bool| -> Vec<usize> {
        let one = |n: &u16| episodes.iter().position(|e| find(*n, e));
        let found: Option<Vec<usize>> = release.absolute.iter().map(one).collect();
        found.unwrap_or_default()
    };
    if let Means::Season(season) = title {
        for order in ORDERS {
            ways.add(all(&|n, e| e.at(order, season, n)));
        }
    }
    if ways.0.is_empty() {
        // Some lists begin anew with each season. The first one counts then.
        for order in [Order::Tvdb, Order::Scene, Order::AniDb, Order::Own] {
            let season = |at: &usize| {
                let of = episodes[*at].places.iter().find(|p| p.order == order);
                of.map_or(u16::MAX, |p| p.season)
            };
            let one = |n: &u16| {
                let fits = (0..episodes.len()).filter(|at| episodes[*at].counted(order, *n));
                fits.min_by_key(season)
            };
            let found: Option<Vec<usize>> = release.absolute.iter().map(one).collect();
            ways.add(found.unwrap_or_default());
        }
    }
    // Without a list that counts through: the order of the regular episodes.
    if ways.0.is_empty() {
        let mut regular: Vec<(u16, u16, usize)> = Vec::new();
        for order in [Order::Tvdb, Order::Own] {
            let place = |e: &Episode| e.places.iter().find(|p| p.order == order).copied();
            let some = episodes.iter().enumerate();
            regular = some
                .filter_map(|(at, e)| place(e).map(|p| (p.season, p.number, at)))
                .filter(|p| p.0 > 0)
                .collect();
            if !regular.is_empty() {
                break;
            }
        }
        regular.sort_unstable();
        let one = |n: &u16| Some(regular.get(usize::from(*n).checked_sub(1)?)?.2);
        let found: Option<Vec<usize>> = release.absolute.iter().map(one).collect();
        ways.add(found.unwrap_or_default());
    }
    let several = episodes
        .iter()
        .any(|e| e.places.iter().any(|p| p.season > 1));
    let mut placed = ways.decide(release, episodes)?;
    let title_fits = |placed: &Placed| {
        let titles = placed
            .episodes
            .iter()
            .map(|at| episodes[*at].title.as_str());
        likeness(&release.about, &titles.collect::<Vec<_>>().join(" ")) >= 50
    };
    if title == Means::Unclear && several && !title_fits(&placed) {
        placed.doubt = placed.doubt.or(Some(Doubt::Title));
    }
    Some(placed)
}

/// The names of a series, for the question which season a title means.
#[derive(Clone, Debug, Default)]
pub struct Names {
    /// Its title, and the original one.
    pub titles: Vec<String>,
    /// All others that are known, also those of single seasons.
    pub aliases: Vec<String>,
    /// The names of each season, with those of the anime index.
    pub seasons: Vec<(u16, Vec<String>)>,
}

/// `K-On!!` is another season than `K-On!`, so these marks can count.
fn strict(title: &str) -> String {
    let marks = title.trim_end().chars().rev();
    let marks: String = marks.take_while(|c| matches!(c, '!' | '?')).collect();
    fold(title) + &marks
}

/// `2nd Season`, `Season 2`, `S2` and a plain `2` behind a title.
fn ordinal(rest: &str) -> Option<u16> {
    let bare = rest.strip_prefix("season").or(rest.strip_prefix('s'));
    let bare = bare.unwrap_or(rest);
    let bare = bare.strip_suffix("season").unwrap_or(bare);
    let ends = ["nd", "rd", "th"].iter().find_map(|e| bare.strip_suffix(e));
    let number = ends.unwrap_or(bare).parse().ok()?;
    (2..=20).contains(&number).then_some(number)
}

/// Which season the title of a release means.
pub fn means(release: &Release, names: &Names) -> Means {
    let titles = std::iter::once(&release.title).chain(&release.also);
    let mut all = titles.map(|t| meaning(t, names));
    all.find(|m| *m != Means::Unclear).unwrap_or(Means::Unclear)
}

fn meaning(title: &str, names: &Names) -> Means {
    let season = |number: u16| match number {
        0 => Means::Unclear,
        // The first season mostly has the name of the series.
        1 => Means::Series,
        _ => Means::Season(number),
    };
    for key in [strict, fold as fn(&str) -> String] {
        let title = key(title);
        if names.titles.iter().any(|t| key(t) == title) {
            return Means::Series;
        }
        let mut fits = names.seasons.iter();
        let mut fits = fits
            .by_ref()
            .filter(|s| s.1.iter().any(|n| key(n) == title));
        if let Some(first) = fits.next() {
            return match fits.next() {
                None => season(first.0),
                Some(_) => Means::Unclear,
            };
        }
    }
    let title = fold(title);
    let all = names.titles.iter().chain(&names.aliases);
    let known: Vec<String> = all.map(|t| fold(t)).filter(|t| t.len() > 2).collect();
    // The longest known name in front, and what follows it.
    let front = known
        .iter()
        .filter(|k| **k != title && title.starts_with(*k));
    let Some(front) = front.max_by_key(|k| k.len()) else {
        return match known.contains(&title) {
            true => Means::Series,
            false => Means::Unclear,
        };
    };
    let rest = &title[front.len()..];
    let mut named = names.seasons.iter();
    if let Some(found) = named.find(|s| s.1.iter().any(|n| fold(n) == rest)) {
        return season(found.0);
    }
    match ordinal(rest) {
        Some(number) if names.seasons.iter().any(|s| s.0 == number) => Means::Season(number),
        _ if rest.len() == 4 && rest.starts_with(['1', '2']) && rest.parse::<u16>().is_ok() => {
            Means::Series
        }
        _ => Means::Unclear,
    }
}

#[cfg(test)]
mod tests;
