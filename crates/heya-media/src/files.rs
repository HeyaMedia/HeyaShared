//! What a file is, by its name and its place.
use std::{ffi::OsStr, path::Path};

/// What a library holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Movies,
    Tv,
    Anime,
    Music,
    MusicVideos,
    Books,
    Audiobooks,
}

/// A music video name relative to a library root. An artist folder takes
/// precedence over a dash in the song title. At the root, use Artist - Title.
/// Keep alternate cuts distinct and preserve punctuation in the title.
pub fn music_video(path: &Path) -> (&str, &str, Option<&str>) {
    let name = path
        .file_stem()
        .and_then(OsStr::to_str)
        .unwrap_or("")
        .trim();
    let parent = path.parent().and_then(|p| p.iter().next()?.to_str());
    let (artist, title) = match (parent, name.split_once(" - ")) {
        (None, Some(pair)) => pair,
        (Some(dir), Some((credit, song))) if dir.eq_ignore_ascii_case(credit) => (dir, song),
        (dir, _) => (dir.unwrap_or(""), name),
    };
    let suffix = title.strip_suffix(']').and_then(|s| s.rsplit_once('['));
    match suffix {
        Some((base, id)) if !base.trim().is_empty() && youtube_id(id) => {
            (artist.trim(), base.trim(), Some(id))
        }
        _ => (artist.trim(), title.trim(), None),
    }
}

/// The shape of a YouTube upload ID, without the URL.
pub fn youtube_id(value: &str) -> bool {
    value.len() == 11
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// Whether a name counts. Hidden names and the folders of a storage do not.
pub fn visible(name: &OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_lowercase();
    if name.starts_with('.') && name != ".plexmatch" {
        return false;
    }
    !matches!(
        name.as_str(),
        "@eadir" | "#recycle" | "lost+found" | "$recycle.bin" | "system volume information"
    )
}

/// The extras kind a folder name stands for, such as "Behind the Scenes" or "Trailers".
pub fn extras_folder(name: &str) -> Option<&'static str> {
    let key = name.to_ascii_lowercase().replace([' ', '-', '_'], "");
    Some(match key.as_str() {
        "behindthescenes" => "behindthescenes",
        "deletedscenes" => "deleted",
        "ed" | "eds" | "ending" | "endings" | "nced" | "nceds" => "ending",
        "op" | "ops" | "opening" | "openings" | "ncop" | "ncops" => "opening",
        "pv" | "pvs" | "trailer" | "trailers" => "trailer",
        "featurette" | "featurettes" => "featurette",
        "interview" | "interviews" => "interview",
        "sample" | "samples" => "sample",
        "short" | "shorts" => "short",
        "scene" | "scenes" => "scene",
        "extras" | "other" => "other",
        _ => return None,
    })
}

/// The kind of an extra, by its folder or the end of its name.
pub fn extra(path: &Path) -> Option<&'static str> {
    for parent in path.ancestors().skip(1).filter_map(Path::file_name) {
        if let Some(asset) = extras_folder(&parent.to_string_lossy()) {
            return Some(asset);
        }
    }
    let stem = path.file_stem()?.to_str()?.to_ascii_lowercase();
    if stem == "sample" {
        return Some("sample");
    }
    [
        "trailer",
        "deleted",
        "featurette",
        "sample",
        "behindthescenes",
        "interview",
        "other",
        "short",
        "scene",
    ]
    .into_iter()
    .find(|suffix| stem.ends_with(&format!("-{suffix}")))
}

/// The names that Kodi gives its kinds of picture, alone or after the name of
/// the film, and some older ones.
fn artwork(stem: &str) -> Option<&'static str> {
    Some(match stem {
        "poster" | "folder" | "cover" | "primary" => "poster",
        "banner" => "banner",
        "clearart" | "art" => "art",
        "cutout" => "cutout",
        "cdart" | "disc" | "discart" => "disc",
        "clearlogo" | "logo" => "logo",
        "landscape" | "thumb" => "thumb",
        _ if stem.starts_with("season") && stem.ends_with("-poster") => "season_poster",
        // The other pictures of a season belong to no kind of the series.
        _ if stem.starts_with("season") && stem.ends_with("-banner") => return None,
        _ if stem.ends_with("-banner") => "banner",
        _ if stem.ends_with("-clearart") => "art",
        _ if stem.ends_with("-cutout") => "cutout",
        _ if stem.ends_with("-thumb") || stem.ends_with("-landscape") => "thumb",
        _ if stem.ends_with("-poster") || stem.ends_with("-cover") => "poster",
        _ if stem.ends_with("-fanart") || stem.ends_with("-backdrop") => "backdrop",
        _ if stem.ends_with("-logo") || stem.ends_with("-clearlogo") => "logo",
        _ if matches!(
            stem.trim_end_matches(|c: char| c.is_ascii_digit())
                .trim_end_matches(['-', '_']),
            "backdrop" | "fanart"
        ) =>
        {
            "backdrop"
        }
        _ => return None,
    })
}

/// Whether this ending, in small letters, is one of a sound file.
pub fn audio_extension(ext: &str) -> bool {
    matches!(
        ext,
        "flac"
            | "mp3"
            | "m4a"
            | "m4b"
            | "aac"
            | "ogg"
            | "oga"
            | "wav"
            | "opus"
            | "wma"
            | "alac"
            | "aiff"
            | "aif"
    )
}

/// What a file is in a library of this kind, and more exactly which picture,
/// extra or index. `None` for a file that says nothing.
pub fn classify(kind: Kind, path: &Path) -> Option<(&'static str, Option<&'static str>)> {
    let name = path.file_name()?.to_str()?.to_ascii_lowercase();
    if name == ".plexmatch" {
        return Some(("plexmatch", None));
    }
    let (stem, ext) = name.rsplit_once('.')?;
    let video = matches!(
        kind,
        Kind::Movies | Kind::Tv | Kind::Anime | Kind::MusicVideos
    );
    if video
        && path
            .ancestors()
            .skip(1)
            .filter_map(Path::file_name)
            .any(|name| {
                name.to_str()
                    .is_some_and(|s| s.to_ascii_lowercase().ends_with(".trickplay"))
            })
    {
        return matches!(
            ext,
            "jpg" | "jpeg" | "png" | "webp" | "bif" | "vtt" | "json"
        )
        .then_some(("index", Some("trickplay")));
    }
    match ext {
        "bif" | "tpi" | "mta" if video => Some(("index", Some("trickplay"))),
        "vtt" | "json"
            if video
                && [
                    "-trickplay",
                    ".trickplay",
                    "-thumbnails",
                    ".thumbnails",
                    "-sprites",
                ]
                .iter()
                .any(|suffix| stem.ends_with(suffix)) =>
        {
            Some(("index", Some("trickplay")))
        }
        "nfo" if !stem.is_empty() => Some(("nfo", None)),
        "jpg" | "jpeg" | "png" | "webp" | "gif" => {
            Some(("artwork", Some(artwork(stem).unwrap_or("adjacent"))))
        }
        "srt" | "vtt" | "ssa" | "ass" | "sub" | "idx" | "sup" | "smi" | "ttml" if video => {
            Some(("subtitle", None))
        }
        "lrc" if kind == Kind::Music => Some(("lyrics", None)),
        "mkv" | "mp4" | "avi" | "mov" | "m4v" | "wmv" | "webm" | "ts" | "m2ts" | "mpg" | "mpeg"
            if video =>
        {
            if kind == Kind::MusicVideos {
                // An artist or song can itself be named Shorts or Trailer.
                return Some(("primary", None));
            }
            Some(match extra(path) {
                Some(asset) => ("extra", Some(asset)),
                None => ("primary", None),
            })
        }
        ext if audio_extension(ext) && matches!(kind, Kind::Music | Kind::Audiobooks) => {
            Some(("primary", None))
        }
        "epub" | "pdf" | "mobi" | "azw3" | "cbz" | "cbr" | "cb7" | "cbt" | "fb2" | "txt"
            if kind == Kind::Books =>
        {
            Some(("primary", None))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn music_video_paths_keep_the_cut_and_upload() {
        assert_eq!(
            music_video(Path::new("Shore - Drift [example_123].mp4")),
            ("Shore", "Drift", Some("example_123"))
        );
        assert_eq!(
            music_video(Path::new("Shore/shore - Drift (Live).mkv")),
            ("Shore", "Drift (Live)", None)
        );
        assert_eq!(
            music_video(Path::new("Shore/Drift - Take 2 [1080p].webm")),
            ("Shore", "Drift - Take 2 [1080p]", None)
        );
        assert_eq!(
            classify(Kind::MusicVideos, Path::new("Shorts/Drift.mp4")),
            Some(("primary", None))
        );
        assert_eq!(classify(Kind::MusicVideos, Path::new("Drift.flac")), None);
    }

    #[test]
    fn classes_respect_the_library_and_extra_markers() {
        for (kind, path, class) in [
            (
                Kind::Tv,
                "TV/NCOPs/intro.mkv",
                Some(("extra", Some("opening"))),
            ),
            (
                Kind::Movies,
                "Trailer Days (2006).MKV",
                Some(("primary", None)),
            ),
            (
                Kind::Movies,
                "Film-trailer.mp4",
                Some(("extra", Some("trailer"))),
            ),
            (
                Kind::Music,
                "Sample/01 - Track.mp3",
                Some(("primary", None)),
            ),
            (Kind::Tv, "theme.mp3", None),
            (
                Kind::Tv,
                "season01-poster.JPG",
                Some(("artwork", Some("season_poster"))),
            ),
            (
                Kind::Music,
                "Paper Boats/cutout.png",
                Some(("artwork", Some("cutout"))),
            ),
            (
                Kind::Movies,
                "Film (2006)-clearart.png",
                Some(("artwork", Some("art"))),
            ),
            (
                Kind::Movies,
                "Film (2006)-clearlogo.png",
                Some(("artwork", Some("logo"))),
            ),
            (
                Kind::Tv,
                "season01-banner.jpg",
                Some(("artwork", Some("adjacent"))),
            ),
            (Kind::Books, "Volume 1.CBZ", Some(("primary", None))),
            (Kind::Music, "copy.flac.part", None),
        ] {
            assert_eq!(classify(kind, Path::new(path)), class, "{path}");
        }
    }
}
