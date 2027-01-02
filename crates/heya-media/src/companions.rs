//! Which NFO files, subtitles, lyrics and pictures belong to which media file.
use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::{files::Kind, subtitles};

/// A file that belongs to a video, a song or a book.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct Companion<'a> {
    pub path: &'a str,
    #[serde(skip)]
    pub stamp: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    language: Option<&'a str>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    forced: bool,
    #[serde(skip)]
    is_default: bool,
}

impl<'a> Companion<'a> {
    pub fn language(&self) -> Option<&'a str> {
        self.language
    }

    pub fn forced(&self) -> bool {
        self.forced
    }

    pub fn is_default(&self) -> bool {
        self.is_default
    }
}

const MAX_ASSETS: usize = 128;

#[derive(Default)]
struct Assets<'a> {
    visible: Vec<Companion<'a>>,
    revision: Sha256,
}

/// The companions of a folder tree. Put in every file, then ask for each video.
#[derive(Default)]
pub struct Index<'a> {
    by_directory: HashMap<String, Assets<'a>>,
    by_stem: HashMap<String, Assets<'a>>,
    metadata: HashMap<String, Option<Companion<'a>>>,
    /// The media names, and those that another differs from only in case.
    media: HashMap<String, &'a str>,
    twins: HashSet<String>,
    /// How many videos a folder holds, extras left out.
    videos: HashMap<String, usize>,
    /// Subtitles by each start of their name that ends before a dot, and what
    /// stands behind it. Those that `by_stem` has under this name are left out.
    behind: HashMap<String, Vec<Behind<'a>>>,
    /// All subtitles of a folder and of its `Subs`.
    subtitles: HashMap<String, Vec<(&'a str, &'a str)>>,
}

struct Behind<'a> {
    path: &'a str,
    stamp: &'a str,
    /// Such as `.eng.0`, or the whole name.
    rest: &'a str,
}

impl<'a> Index<'a> {
    /// `class` and `asset` are what [`crate::files::classify`] says. The stamp
    /// changes whenever the file does.
    pub fn insert(&mut self, path: &'a str, stamp: &'a str, class: &str, asset: Option<&str>) {
        let (dir, filename) = split(path);
        let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
        let key = stem.to_ascii_lowercase();
        let mut companion = Companion {
            path,
            stamp,
            language: None,
            forced: false,
            is_default: false,
        };
        let bucket = match class {
            "nfo" | "plexmatch" => {
                self.metadata
                    .entry(join(dir, filename))
                    .and_modify(|candidate| *candidate = None)
                    .or_insert(Some(companion));
                return;
            }
            "subtitle" => {
                let mut base = stem;
                while let Some((name, suffix)) = base.rsplit_once('.') {
                    if suffix.eq_ignore_ascii_case("forced") {
                        companion.forced = true;
                    } else if suffix.eq_ignore_ascii_case("default") {
                        companion.is_default = true;
                    } else if ["sdh", "cc"].iter().any(|s| suffix.eq_ignore_ascii_case(s)) {
                        // These labels are independent of the language.
                    } else if language(suffix) {
                        companion.language = Some(suffix);
                    } else {
                        break;
                    }
                    base = name;
                }
                let known = without_video_ext(base);
                self.insert_subtitle(path, stamp, known);
                self.by_stem.entry(join(dir, known)).or_default()
            }
            "lyrics" => self.by_stem.entry(join(dir, stem)).or_default(),
            "index" => {
                let (scope, owner) = trickplay_owner(path).unwrap_or((dir, stem));
                let base = [
                    "-320",
                    "-240",
                    "-trickplay",
                    ".trickplay",
                    "-thumbnails",
                    ".thumbnails",
                    "-sprites",
                ]
                .into_iter()
                .find_map(|suffix| owner.strip_suffix(suffix))
                .unwrap_or(owner);
                let base = without_video_ext(base);
                self.by_stem.entry(join(scope, base)).or_default()
            }
            "artwork" => {
                if let Some((name, _)) = key.rsplit_once('-').filter(|(_, s)| {
                    matches!(
                        *s,
                        "poster"
                            | "thumb"
                            | "fanart"
                            | "backdrop"
                            | "logo"
                            | "cover"
                            | "banner"
                            | "clearart"
                            | "clearlogo"
                            | "cutout"
                            | "landscape"
                    ) && asset != Some("season_poster")
                }) {
                    self.by_stem.entry(join(dir, name)).or_default()
                } else if asset == Some("adjacent") {
                    self.by_stem.entry(join(dir, stem)).or_default()
                } else {
                    self.by_directory.entry(dir.to_owned()).or_default()
                }
            }
            "primary" | "extra" => {
                if class == "primary" {
                    *self.videos.entry(dir.to_owned()).or_default() += 1;
                }
                let key = join(dir, stem);
                if self
                    .media
                    .insert(key.clone(), stem)
                    .is_some_and(|other| other != stem)
                {
                    self.twins.insert(key);
                }
                return;
            }
            _ => return,
        };
        observe(&mut bucket.revision, &companion);
        if bucket.visible.len() < MAX_ASSETS {
            bucket.visible.push(companion);
        }
    }

    fn insert_subtitle(&mut self, path: &'a str, stamp: &'a str, known: &str) {
        let (dir, filename) = split(path);
        let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
        let (above, last) = split(dir);
        let home = match subtitles::folder(last) {
            true => above,
            false => dir,
        };
        let listed = self.subtitles.entry(home.to_owned()).or_default();
        listed.push((path, stamp));
        // `Subs/Tide S01E02/2_English.srt`: a folder for each episode.
        let (upper, middle) = split(above);
        if home == dir && subtitles::folder(middle) {
            let all = self.behind.entry(join(upper, last)).or_default();
            all.push(Behind {
                path,
                stamp,
                rest: stem,
            });
        }
        let ends = stem
            .match_indices('.')
            .map(|(at, _)| at)
            .filter(|at| *at > 0);
        for end in ends.chain([stem.len()]) {
            if home == dir && end == known.len() {
                continue;
            }
            let all = self.behind.entry(join(home, &stem[..end])).or_default();
            all.push(Behind {
                path,
                stamp,
                rest: &stem[end..],
            });
        }
    }

    /// The subtitles of a video whose names do not follow the usual form.
    fn other_subtitles(&self, dir: &str, stem: &str) -> Vec<Companion<'a>> {
        let folder = split(dir).1;
        let key = join(dir, stem);
        let own = |path: &'a str, stamp: &'a str, said: &str| Companion {
            path,
            stamp,
            language: subtitles::language(said),
            forced: subtitles::says(said, "forced"),
            is_default: subtitles::says(said, "default"),
        };
        // The longest name of a video that a subtitle begins with has it.
        let of_another = |path: &str| {
            let name = split(path).1;
            name.match_indices('.').any(|(at, _)| {
                let other = join(dir, &name[..at]);
                other.len() > key.len() && self.media.contains_key(&other)
            })
        };
        let mut all: Vec<Companion<'a>> = self
            .behind
            .get(&key)
            .into_iter()
            .flatten()
            .filter(|b| !of_another(b.path) && subtitles::same_episode(b.rest, stem, folder))
            .map(|b| own(b.path, b.stamp, b.rest))
            .collect();
        if self.videos.get(dir) == Some(&1) {
            for &(path, stamp) in self.subtitles.get(dir).into_iter().flatten() {
                let (place, name) = split(path);
                let said = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
                let begins = said.match_indices('.').map(|(at, _)| at);
                let named = begins
                    .chain([said.len()])
                    .any(|at| self.media.contains_key(&join(dir, &said[..at])));
                let fits = subtitles::same_episode(said, stem, folder)
                    && (place != dir || subtitles::same_title(said, stem, folder));
                if !named && fits && !all.iter().any(|c| c.path == path) {
                    all.push(own(path, stamp, said));
                }
            }
        }
        all.sort_unstable_by_key(|c| c.path);
        all.truncate(MAX_ASSETS);
        all
    }

    /// What belongs to this file. `revision` takes in all of it, so that it
    /// changes when a companion does.
    pub fn for_media(&self, kind: Kind, file: &str, revision: &mut Sha256) -> Vec<Companion<'a>> {
        let mut found = Vec::new();
        if self.metadata.is_empty() && self.by_stem.is_empty() && self.by_directory.is_empty() {
            return found;
        }
        let (dir, filename) = split(file);
        let stem = filename.rsplit_once('.').map_or(filename, |(stem, _)| stem);
        found.extend(
            self.metadata
                .get(&join(dir, &format!("{stem}.nfo")))
                .copied()
                .flatten(),
        );
        let path = Path::new(file);
        let scopes = match kind {
            Kind::Movies => &["movie.nfo"][..],
            Kind::MusicVideos => &[], // Only a sidecar named for this video applies.
            Kind::Tv | Kind::Anime => &["season.nfo", "tvshow.nfo", ".plexmatch"][..],
            Kind::Music => &["album.nfo", "artist.nfo"][..],
            Kind::Books | Kind::Audiobooks => &["book.nfo"][..],
        };
        for scope in scopes {
            // A series or album can have several subdirectories. The nearest
            // named sidecar owns the scope, matching the catalog name parser.
            found.extend(
                path.ancestors()
                    .skip(1)
                    .filter_map(Path::to_str)
                    .find_map(|dir| self.metadata.get(&join(dir, scope)))
                    .copied()
                    .flatten(),
            );
        }
        for hint in &found {
            observe(revision, hint);
        }
        let direct = self.by_stem.get(&join(dir, stem));
        let shared = (!dir.is_empty())
            .then(|| self.by_directory.get(dir))
            .flatten();
        let parent = Path::new(dir).parent().and_then(Path::to_str);
        let scope = match kind {
            Kind::Tv | Kind::Anime
                if dir.rsplit('/').next().is_some_and(|s| {
                    let s = s.to_ascii_lowercase();
                    s.starts_with("season") || s == "specials"
                }) =>
            {
                parent
            }
            Kind::Music | Kind::Audiobooks
                if dir.rsplit('/').next().is_some_and(|s| {
                    let s = s.to_ascii_lowercase();
                    s.strip_prefix("disc")
                        .or_else(|| s.strip_prefix("disk"))
                        .or_else(|| s.strip_prefix("cd"))
                        .is_some_and(|n| n.trim().parse::<u16>().is_ok())
                        || s == "bonus disc"
                }) =>
            {
                parent
            }
            _ => None,
        };
        let parent_art = scope
            .filter(|scope| !scope.is_empty())
            .and_then(|scope| self.by_directory.get(scope));
        let mut assets = Vec::new();
        for bucket in [direct, shared, parent_art].into_iter().flatten() {
            revision.update(bucket.revision.clone().finalize());
            assets.extend(bucket.visible.iter().copied());
        }
        // Beside names that differ only in case, each keeps its own files.
        if self.twins.contains(&join(dir, stem)) {
            let own = join(dir, stem);
            assets.retain(|asset| {
                let (folder, name) = split(asset.path);
                folder != dir || !join(folder, name).starts_with(&own) || name.starts_with(stem)
            });
        }
        if matches!(
            kind,
            Kind::Movies | Kind::Tv | Kind::Anime | Kind::MusicVideos
        ) {
            // Only what is found here changes the revision, so that files
            // without such subtitles are not read again.
            for other in self.other_subtitles(dir, stem) {
                if !assets.iter().any(|asset| asset.path == other.path) {
                    observe(revision, &other);
                    assets.push(other);
                }
            }
        }
        assets.sort_unstable_by_key(|asset| asset.path);
        // Keep every asset in inventory and in the dependency fingerprint,
        // with a bounded association list for reports and workers.
        found.extend(assets.into_iter().take(MAX_ASSETS));
        found
    }
}

fn observe(revision: &mut Sha256, companion: &Companion<'_>) {
    revision.update(companion.path);
    revision.update([0]);
    revision.update(companion.stamp);
    revision.update([0]);
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

/// A key that ignores the case of the file name, not of its folders.
fn join(dir: &str, filename: &str) -> String {
    let filename = filename.to_ascii_lowercase();
    if dir.is_empty() {
        filename
    } else {
        format!("{dir}/{filename}")
    }
}

fn without_video_ext(value: &str) -> &str {
    value
        .rsplit_once('.')
        .filter(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "mkv" | "mp4" | "avi" | "mov" | "webm" | "m4v"
            )
        })
        .map_or(value, |(stem, _)| stem)
}

fn language(value: &str) -> bool {
    let (language, region) = value.split_once('-').unwrap_or((value, ""));
    (2..=3).contains(&language.len())
        && language.bytes().all(|b| b.is_ascii_alphabetic())
        && (region.is_empty()
            || ((2..=4).contains(&region.len())
                && region.bytes().all(|b| b.is_ascii_alphanumeric())))
}

fn trickplay_owner(path: &str) -> Option<(&str, &str)> {
    let end = path.to_ascii_lowercase().find(".trickplay/")?;
    Some(split(&path[..end]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files;

    /// The subtitles of each video, as `name: language name`.
    fn of(kind: Kind, video: &str, files: &[&str]) -> Vec<String> {
        let mut index = Index::default();
        for path in files {
            let (class, asset) = files::classify(kind, Path::new(path)).expect(path);
            index.insert(path, "1", class, asset);
        }
        let all = index.for_media(kind, video, &mut Sha256::new());
        all.iter()
            .map(|c| {
                let forced = if c.forced() { " forced" } else { "" };
                let code = c.language().unwrap_or("-");
                format!("{code}{forced} {}", split(c.path).1)
            })
            .collect()
    }

    #[test]
    fn a_film_has_all_subtitles_of_its_folder() {
        let all = [
            "Ferry (2021)/ferry-tin.mkv",
            "Ferry (2021)/ferry-tin.eng.srt",
            "Ferry (2021)/ferry-tin.eng.0.srt",
            "Ferry (2021)/ferry-tin.Danish.forced.srt",
            "Ferry (2021)/Ferry.2021.ger.srt",
            "Ferry (2021)/Tide.1987.ger.srt",
            "Ferry (2021)/Subs/2_Swedish.srt",
        ];
        assert_eq!(
            of(Kind::Movies, all[0], &all),
            [
                "de Ferry.2021.ger.srt",
                "sv 2_Swedish.srt",
                "da forced ferry-tin.Danish.forced.srt",
                "en ferry-tin.eng.0.srt",
                "eng ferry-tin.eng.srt",
            ]
        );
    }

    #[test]
    fn each_episode_has_only_its_own() {
        let all = [
            "Tide/Season 01/Tide S01E01.mkv",
            "Tide/Season 01/Tide S01E02.mkv",
            "Tide/Season 01/Tide S01E02.en.srt",
            "Tide/Season 01/Subs/Tide S01E01.da.srt",
            "Tide/Season 01/Subs/Tide S01E02/3_French.srt",
            "Tide/Season 01/Subs/English.srt",
        ];
        assert_eq!(of(Kind::Tv, all[0], &all), ["da Tide S01E01.da.srt"]);
        let second = ["fr 3_French.srt", "en Tide S01E02.en.srt"];
        assert_eq!(of(Kind::Tv, all[1], &all), second);
        // The only file of a season does not take those of the others.
        let one = [
            "Tide/Season 01/Tide S01E01.mkv",
            "Tide/Season 01/Tide S01E02.en.srt",
            "Tide/Season 01/Tide.S01E01.720p.en.srt",
        ];
        assert_eq!(of(Kind::Tv, one[0], &one), ["en Tide.S01E01.720p.en.srt"]);
    }

    #[test]
    fn a_longer_name_goes_first() {
        let all = [
            "Films/Ferry.mkv",
            "Films/Ferry.Night.mkv",
            "Films/Ferry.Night.x.en.srt",
            "Films/Night.It.mkv",
            "Films/Night.It.srt",
        ];
        assert!(of(Kind::Movies, all[0], &all).is_empty());
        assert_eq!(of(Kind::Movies, all[1], &all), ["en Ferry.Night.x.en.srt"]);
        assert_eq!(of(Kind::Movies, all[3], &all), ["- Night.It.srt"]);
    }

    #[test]
    fn a_usual_name_leaves_the_revision_alone() {
        let revision = |more: bool| {
            let mut index = Index::default();
            index.insert("Ferry/Ferry.mkv", "1", "primary", None);
            index.insert("Ferry/Ferry.en.srt", "2", "subtitle", None);
            if more {
                index.insert("Ferry/Ferry.en.0.srt", "3", "subtitle", None);
            }
            let mut revision = Sha256::new();
            index.for_media(Kind::Movies, "Ferry/Ferry.mkv", &mut revision);
            revision.finalize()
        };
        let mut before = Sha256::new();
        let mut bucket = Sha256::new();
        for part in ["Ferry/Ferry.en.srt", "\0", "2", "\0"] {
            bucket.update(part);
        }
        before.update(bucket.finalize());
        assert_eq!(revision(false), before.finalize());
        assert_ne!(revision(true), revision(false));
    }
}
