//! The technical words of a name.
use crate::{Release, pattern};
use regex::Regex;
use serde::Serialize;
use std::sync::LazyLock;

/// Where the picture was taken from, the worst first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub enum Source {
    Workprint,
    Cam,
    Telesync,
    Telecine,
    Screener,
    /// A disc for one part of the world, before the others had it.
    Regional,
    Tv,
    Dvd,
    WebRip,
    Web,
    Bluray,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum Codec {
    Mpeg2,
    Xvid,
    H264,
    H265,
    Vc1,
    Av1,
}

macro_rules! languages {
    ($($name:ident: $words:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
        pub enum Language { $($name,)* }
        /// Each language with the words that name it.
        const LANGUAGES: &[(Language, &str)] = &[$((Language::$name, $words),)*];
        impl Language {
            /// The language with this English name.
            pub fn named(name: &str) -> Option<Self> {
                match name { $(stringify!($name) => Some(Language::$name),)* _ => None }
            }
        }
    };
}

languages! {
    English: "english|eng",
    German: "german|ger|deutsch",
    French: "french|truefrench|vff|vfq|vf2|vfi|vf",
    Italian: "italian|ita",
    Spanish: "spanish|spa|esp|castellano|latino",
    Portuguese: "portuguese|por|ptbr|pt-br|dublado",
    Dutch: "dutch|nl|flemish",
    Danish: "danish|dan|dansk|dk",
    Swedish: "swedish|swe|swesub",
    Norwegian: "norwegian|nor|norsk",
    Finnish: "finnish|fin",
    Icelandic: "icelandic|ice",
    Polish: "polish|pol|pl|pldub",
    Czech: "czech|cze|cz",
    Slovak: "slovak|sk",
    Hungarian: "hungarian|hun",
    Romanian: "romanian|rum|ro",
    Bulgarian: "bulgarian|bul|bgaudio",
    Greek: "greek|gre",
    Turkish: "turkish|tur",
    Russian: "russian|rus",
    Ukrainian: "ukrainian|ukr",
    Hebrew: "hebrew|heb|hebdub",
    Arabic: "arabic|ara",
    Persian: "persian|per",
    Hindi: "hindi|hin",
    Tamil: "tamil|tam",
    Telugu: "telugu|tel",
    Malayalam: "malayalam|mal",
    Kannada: "kannada|kan",
    Bengali: "bengali",
    Japanese: "japanese|jap|jpn",
    Korean: "korean|kor",
    Chinese: "chinese|chi|mandarin|cantonese",
    Thai: "thai|tha",
    Vietnamese: "vietnamese",
    Catalan: "catalan|cat",
}

/// Words that are technical wherever they stand.
const STRONG: &str = r"(?:(?:bd)?\d{3,4}[pi]|3840x2160|1920x1080|1280x720|(?:uhd ?)?(?:blu-?ray|bluray|bdrip|brrip|bdremux|bd-?rip|br-?rip)|web-?dl|web-?rip|webhd|amzn|hdtv(?:rip)?|pdtv|dsr(?:ip)?|dvd-?rip|dvd-?r|dvd[59]|hd-?dvd|remux|[xh][ -]?26[456]|hevc|avc|xvid|divx|av1|vc-?1|mpeg-?2|hdrip|telesync|hdts|hdcam|camrip|dvdscr|bdscr|ddp? ?[257] [01]|10-?bit)";

/// The place of the first technical word, but not at the very start.
pub fn first(flat: &str) -> Option<usize> {
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| pattern(&format!(r"(?i)(?:^|[ -])({STRONG})(?:[ +-]|$)")));
    let mut from = 0;
    while let Some(found) = WORD.captures_at(flat, from) {
        let word = found.get(1)?;
        if !flat[..word.start()].trim_matches([' ', '-']).is_empty() {
            return Some(word.start());
        }
        from = word.end();
    }
    None
}

fn word(words: &str) -> Regex {
    pattern(&format!(r"(?i)(?:^|[ +-])(?:{words})(?:[ +-]|$)"))
}

struct Words {
    sources: Vec<(Source, Regex)>,
    codecs: Vec<(Codec, Regex)>,
    languages: Vec<(Language, Regex)>,
    editions: Vec<(&'static str, Regex)>,
}

static WORDS: LazyLock<Words> = LazyLock::new(|| {
    Words {
    // The first that fits counts.
    sources: [
        (Source::Workprint, "workprint"),
        (Source::Cam, "hdcam|camrip|hqcam|cam-?rip"),
        (Source::Telesync, "telesync|hdts|hd-ts|tsrip|pdvd|predvd(?:rip)?"),
        (Source::Telecine, "telecine|hdtc|hd-tc"),
        (Source::Screener, "dvd-?scr|bd-?scr|web-?scr|(?:dvd|web)?screener"),
        (Source::Web, "web-?dl|webhd|web-?hd|itunes(?:hd)?"),
        (Source::WebRip, "web-?rip|web-?cap|hdrip"),
        (Source::Bluray, r"blu-?ray|bluray|bdrip|brrip|bd-?rip|br-?rip|bd(?:\d{3,4}p)?|bdremux|bdmv|bd25|bd50|bd66|bd100|uhdbd|hd-?dvd|hddvd(?:rip)?|bdmux|uhd ?remux"),
        (Source::Dvd, "dvd|dvd-?rip|dvd-?r|dvd[59]|dvdmux|dvdremux|ntsc|pal|xvidvd"),
        (Source::Tv, "hdtv(?:rip)?|pdtv|sdtv|dsr(?:ip)?|tvrip|satrip|dthrip|dvb(?:rip)?|uhdtv|ahdtv|hd-?tv|tv-?rip"),
        // These can also be words of a title, so the clear ones come first.
        (Source::Workprint, "wp"),
        (Source::Cam, "cam"),
        (Source::Telesync, "ts"),
        (Source::Telecine, "tc"),
        (Source::Screener, "scr"),
        (Source::Regional, "r5|regional"),
        (Source::Web, "web|amzn|nf|dsnp|hmax|atvp|pcok|hulu|itunes"),
    ]
    .map(|(source, words)| (source, word(words)))
    .into(),
    codecs: [
        (Codec::H265, "[xh][ -]?265|hevc"),
        (Codec::H264, "[xh][ -]?264|avc"),
        (Codec::Av1, "av1"),
        (Codec::Vc1, "vc-?1"),
        (Codec::Xvid, "xvid|divx"),
        (Codec::Mpeg2, "mpeg-?2"),
    ]
    .map(|(codec, words)| (codec, word(words)))
    .into(),
    languages: LANGUAGES.iter().map(|(l, words)| (*l, word(words))).collect(),
    editions: [
        ("Director's Cut", "director'?s? (?:cut|edition)|dc"),
        ("Extended", "extended"),
        ("Theatrical", "theatrical"),
        ("Unrated", "unrated"),
        ("Uncut", "uncut"),
        ("Uncensored", "uncensored"),
        ("Remastered", "remastered|4k remaster(?:ed)?"),
        ("Restored", "restored"),
        ("IMAX", "imax"),
        ("Final Cut", "final cut"),
        ("Ultimate Edition", "ultimate (?:cut|edition)"),
        ("Special Edition", "special edition"),
        ("Collector's Edition", "collector'?s edition"),
        ("Anniversary Edition", r"(?:\d{2,3}th )?anniversary(?: edition)?"),
        ("Open Matte", "open matte"),
        ("Criterion", "criterion"),
        ("Hybrid", "hybrid"),
    ]
    .map(|(name, words)| (name, word(words)))
    .into(),
}
});

fn resolution(tail: &str) -> Option<u16> {
    static LINES: LazyLock<Regex> = LazyLock::new(|| {
        pattern(r"(?i)(?:^|[ -])(?:bd|\d{3,4}x)?(\d{3,4})(?:p|i)(?:\d\d)?(?:[ -]|$)")
    });
    static SIZE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)(?:^|[ -])(\d{3,4})x(\d{3,4})(?:[ -]|$)"));
    static WORD: LazyLock<Regex> = LazyLock::new(|| word("4k|2160|uhd ?(?:web|hdtv)"));
    // A picture without its black bars has fewer lines than its name.
    let named = |lines: u16| match lines {
        0..=240 => 240,
        241..=370 => 360,
        371..=500 => 480,
        501..=600 => 576,
        601..=750 => 720,
        // Four to three, as wide as 720p.
        960 => 720,
        751..=1500 => 1080,
        _ => 2160,
    };
    if let Some(lines) = LINES.captures(tail) {
        return lines[1].parse().ok().map(named);
    }
    if let Some(size) = SIZE.captures(tail) {
        let (wide, high): (u32, u16) = (size[1].parse().ok()?, size[2].parse().ok()?);
        return Some(match wide {
            3800.. => 2160,
            1900.. => 1080,
            1200.. => 720,
            _ => named(high),
        });
    }
    WORD.is_match(tail).then_some(2160)
}

static SUBTITLES: LazyLock<Regex> =
    LazyLock::new(|| pattern(r"(?i)^(?:hard|soft)?-?(?:sub(?:s|bed|titles?|bing)?|esub|hc)\b"));

/// Where the marks begin: before the first clear technical word there can be
/// languages and words such as `internal`, and before those the episode's title.
pub fn marks(flat: &str, from: usize, technical: usize) -> usize {
    static MARK: LazyLock<Regex> = LazyLock::new(|| {
        let languages = LANGUAGES.iter().map(|l| l.1).collect::<Vec<_>>().join("|");
        pattern(&format!(
            r"(?i)^(?:{languages}|multi\d{{0,2}}|dual|audio|dl|ml|nordic|i?nternal|internal|proper|repack|rerip|read-?nfo|dubbed|dub|subbed|sub|subs|uncut|unrated|extended|uncensored|remastered|web|ac3|dts|hdr|dv|ws|hr|4k|uhd)$"
        ))
    });
    let mut start = technical.min(flat.len());
    while start > from {
        let front = flat[from..start].trim_end_matches([' ', '-', '+']);
        let word = front.rfind([' ', '-', '+']).map_or(0, |at| at + 1);
        if front.is_empty() || !MARK.is_match(&front[word..]) {
            break;
        }
        start = from + word;
    }
    start
}

/// Reads the words from `from` on. The first technical one is at `technical`.
pub fn read(flat: &str, name: &str, from: usize, technical: usize, release: &mut Release) {
    static REMUX: LazyLock<Regex> = LazyLock::new(|| word("remux|bdremux|uhdremux|dvdremux"));
    static DISC: LazyLock<Regex> = LazyLock::new(|| {
        word(
            "complete(?: \\w+)? (?:uhd ?)?blu-?ray|bdmv|bd25|bd50|bd66|bd100|dvd-?r|dvd[59]|full disc",
        )
    });
    static HDR: LazyLock<Regex> = LazyLock::new(|| word(r"hdr(?:10)?\+?(?:p)?|hdr10plus|pq|hlg"));
    static VISION: LazyLock<Regex> = LazyLock::new(|| word("dv|dovi|dolby ?vision"));
    static MULTI: LazyLock<Regex> = LazyLock::new(|| {
        word(r"multi\d{0,2}|dual(?:[ -]audio)?|ml|multi[ -]?(?:audio|lang)|nordic")
    });
    // `German DL` speaks two languages, while `WEB-DL` is a source.
    static TWO: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)(?:^|[ -])(web[ -]?)?dl(?:[ -]|$)"));
    static REPAIR: LazyLock<Regex> = LazyLock::new(|| word(r"(proper|repack|rerip)(\d)?|real"));
    static VERSION: LazyLock<Regex> = LazyLock::new(|| word(r"v([2-9])"));

    let tail = &flat[from..];
    let words = &*WORDS;
    release.resolution = resolution(tail);
    release.source = words
        .sources
        .iter()
        .find(|s| s.1.is_match(tail))
        .map(|s| s.0);
    release.codec = words
        .codecs
        .iter()
        .find(|c| c.1.is_match(tail))
        .map(|c| c.0);
    release.remux = REMUX.is_match(tail);
    // A disc keeps the names of its formats, while an encoding names its encoder.
    static UNTOUCHED: LazyLock<Regex> = LazyLock::new(|| word("avc|vc-1|mpeg-2"));
    static LOSSLESS: LazyLock<Regex> = LazyLock::new(|| word("dts-?hd|truehd|l?pcm"));
    let untouched = release.source == Some(Source::Bluray)
        && UNTOUCHED.is_match(tail)
        && LOSSLESS.is_match(tail);
    release.whole_disc = !release.remux && (untouched || DISC.is_match(tail));
    if release.remux && release.source.is_none() {
        release.source = Some(Source::Bluray);
    }
    release.hdr = HDR.is_match(tail);
    release.dolby_vision = VISION.is_match(tail);
    release.several_languages =
        MULTI.is_match(tail) || TWO.captures_iter(tail).any(|two| two.get(1).is_none());
    let marks = marks(flat, from, technical);
    // A step back, since a word needs an edge in front.
    let begin = marks.saturating_sub(1).max(from);
    let begin = (begin..=marks)
        .find(|at| flat.is_char_boundary(*at))
        .unwrap_or(marks);
    let spoken_in = &flat[begin..];
    for (language, words) in &words.languages {
        let spoken = words.find_iter(spoken_in).any(|found| {
            let after = spoken_in[found.end()..].trim_start_matches([' ', '-']);
            let place = begin + found.start()..begin + found.end();
            let written = name[place.clone()].trim_matches(|c: char| !c.is_alphabetic());
            let code = written.len() <= 3;
            // `Ice` can end a title, while `ICE` is a mark.
            let word = match place.start < technical {
                true => written.chars().any(char::is_lowercase),
                false => !written.chars().any(char::is_uppercase),
            };
            !SUBTITLES.is_match(after) && !(code && word)
        });
        if spoken {
            release.languages.push(*language);
        }
    }
    for (edition, words) in &words.editions {
        if words.is_match(tail) {
            release.editions.push((*edition).to_owned());
        }
    }
    for repair in REPAIR.captures_iter(tail) {
        let kind = repair.get(1).map_or("real", |k| k.as_str());
        let number = repair.get(2).and_then(|n| n.as_str().parse::<u8>().ok());
        release.repack |=
            !kind.eq_ignore_ascii_case("proper") && !kind.eq_ignore_ascii_case("real");
        if !kind.eq_ignore_ascii_case("real") {
            release.version = release
                .version
                .max(number.map_or(2, |n| n.saturating_add(1)));
        }
    }
    if let Some(version) = VERSION.captures(tail).and_then(|v| v[1].parse().ok()) {
        release.version = release.version.max(version);
    }
}

/// Where the last technical word ends.
fn last(flat: &str, from: usize) -> usize {
    static ANY: LazyLock<Regex> = LazyLock::new(|| {
        pattern(&format!(
            r"(?i)(?:{STRONG}|web|dts(?:-?(?:hd|x|es))?(?:[ -]?(?:ma|hra))?(?: ?\d [01])?|truehd(?: ?\d [01])?|atmos|flac|e?-?ac-?3(?: ?\d [01])?|aac(?: ?\d [01])?|opus|mp3|l?pcm|ddp?a?\+?|[1257] [01]|[1257]ch|hdr(?:10)?\+?p?|dv|dovi|sdr|8-?bit|multi|dual|dubbed|subbed|proper|repack|internal|complete|{})",
            LANGUAGES[..12]
                .iter()
                .map(|l| l.1)
                .collect::<Vec<_>>()
                .join("|")
        ))
    });
    let mut end = from;
    let mut at = from;
    while let Some(found) = ANY.find_at(flat, at) {
        let before = flat[..found.start()].chars().next_back();
        let after = flat[found.end()..].chars().next();
        let edge = |c: Option<char>| c.is_none_or(|c| c == ' ' || c == '-' || c == '+');
        if edge(before) && edge(after) {
            end = found.end();
        }
        at = found.end().max(at + 1);
        while !flat.is_char_boundary(at) {
            at += 1;
        }
        if at >= flat.len() {
            break;
        }
    }
    end
}

/// The group stands behind the last technical word and a dash. Also gives the
/// place where the technical words stop.
pub fn group(name: &str, flat: &str, from: usize) -> (usize, Option<String>) {
    static ENDING: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(?i)\.(?:mkv|mp4|avi|ts)\b.*$|\.[a-z]{2,3}$"));
    // `[1080p BluRay x265 Group]`, without a dash.
    static CLOSED: LazyLock<Regex> = LazyLock::new(|| pattern(r"^[ ._]+([A-Za-z0-9]{2,20})[\])]"));
    // `-QUAY.REPACK`
    static LATE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"(-[A-Za-z0-9]+)[ .](?:REPACK|PROPER)\d?$"));
    if let Some(late) = LATE.captures(name).and_then(|l| l.get(1))
        && late.start() >= from
    {
        return (flat.len(), Some(late.as_str()[1..].to_owned()));
    }
    // `DDP 5.1 English Quay`: one last word that means nothing else.
    static ALONE: LazyLock<Regex> =
        LazyLock::new(|| pattern(r"^[ ._]([A-Za-z][A-Za-z0-9]{2,19})$"));
    let end = last(flat, from);
    let rest = &name[end..];
    if let Some(alone) = ALONE.captures(rest).and_then(|a| a.get(1))
        && end > from
        && !SUBTITLES.is_match(alone.as_str())
    {
        return (end, Some(alone.as_str().to_owned()));
    }
    let closed = CLOSED.captures(rest).and_then(|c| c.get(1));
    let Some(dash) = rest.find('-') else {
        return match closed {
            Some(group) => (end + group.start(), Some(group.as_str().to_owned())),
            None => (flat.len(), None),
        };
    };
    // A letter in front of the dash belongs to it, as in `D-Z0N3`.
    let letter = rest[..dash].trim_matches(['.', ' ', '_']);
    let start = match letter.len() {
        1 if letter.chars().all(char::is_alphabetic) => dash - 1,
        _ => dash + 1,
    };
    let group = rest[start..].trim_start_matches([' ', '.', '_', '-']);
    let stop = group.find([' ', '[', ']', '(', ')', '{', '}']);
    let mut group = group[..stop.unwrap_or(group.len())].trim_matches(['.', '_', '-']);
    if let Some(ending) = ENDING.find(group) {
        let small = !ending.as_str().chars().any(char::is_uppercase) || ending.len() > 4;
        if small && ending.start() > 1 {
            group = &group[..ending.start()];
        }
    }
    match group.is_empty() || SUBTITLES.is_match(group) {
        true => (flat.len(), None),
        false => (end + dash, Some(group.to_owned())),
    }
}
