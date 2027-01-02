//! Names that one of the two readers got wrong before they became one.
use super::{Entry, Kind, Sidecars, episode, identify};

/// Season, episodes and numbers from the start, in short.
fn said(entry: &Entry) -> String {
    let all = entry.numbers();
    let all = all.iter().map(i32::to_string).collect::<Vec<_>>().join(",");
    let unclear = if entry.from_start { "?" } else { "" };
    match entry.season {
        Some(season) => format!("{season}x{all}{unclear}"),
        None => format!("#{all}"),
    }
}

fn check(kind: Kind, names: &[(&str, &str, &str)]) {
    for (path, open, sure) in names {
        let all = episode(path, kind == Kind::Anime);
        assert_eq!(all.as_ref().map_or("".into(), said), *open, "{path}");
        let (entry, _) = identify(kind, path, &Sidecars::new(), None, None);
        assert_eq!(entry.as_ref().map_or("".into(), said), *sure, "{path}");
    }
}

#[test]
fn a_season_and_an_episode_in_the_name() {
    check(
        Kind::Tv,
        &[
            // The title is a number.
            ("42 (2001)/Season 09/42.S09E11.1080p.mkv", "9x11", "9x11"),
            ("7-3-7 (2018)/Season 02/7-3-7.S02E03.mkv", "2x3", "2x3"),
            ("42/Season 01/42.S01E01.mkv", "1x1", "1x1"),
            ("Shows/42/42.S01E01.mkv", "1x1", "1x1"),
            ("42 (2001)/Season 01/43.S01E01.mkv", "1x1", ""),
            (
                "Quay (2010)/Season 05/Quay.2014.S05.Ep20.1080p.mkv",
                "5x20",
                "5x20",
            ),
            // The season once more.
            (
                "Quay/Season 01/Quay.S01E27-S01E28.1080p.mkv",
                "1x27,28",
                "1x27,28",
            ),
            ("Quay/Season 07/Quay.S07E01.S07E02.mkv", "7x1,2", "7x1,2"),
            ("Quay/Season 01/Quay.1x01-1x02.mkv", "1x1,2", "1x1,2"),
            (
                "Quay/Season 03/Quay.S03E34-E35-S05E06.mkv",
                "3x34,35",
                "3x34,35",
            ),
            ("Quay/Season 03/Quay.S03E21.E2.1080p.mkv", "3x21", "3x21"),
        ],
    );
}

#[test]
fn a_number_with_the_season_of_its_folder() {
    check(
        Kind::Tv,
        &[
            ("Quay (2010)/Season 01/Quay.E09.DVDRip.mkv", "1x9", "1x9"),
            ("Quay (2010)/Season 03/Quay - Episode 09.mkv", "3x9", "3x9"),
            ("Quay (2010)/Quay.E09.DVDRip.mkv", "#9", ""),
            (
                "Quay (2010)/Season 01/[Tin] Quay (01-25) [1080p] (Batch) [1+8] - [Tin] Quay - 08 [1080p].mkv",
                "1x8",
                "1x8",
            ),
            ("Quay 10 (2010)/Season 01/Quay 10.mkv", "", ""),
        ],
    );
}

#[test]
fn anime_can_count_from_the_start() {
    check(
        Kind::Anime,
        &[
            (
                "Kumora (2010)/Season 01/[Tin] Kumora - 03-04 [DVDRip].mkv",
                "#3,4",
                "#3,4",
            ),
            (
                "Kumora (2010)/Season 01/[Tin] Kumora - 03-2019.mkv",
                "#3",
                "#3",
            ),
            (
                "Kumora (2010)/Season 01/[Tin]Kumora.no.Umi.-.07.(Dual Audio.10bit).mkv",
                "#7",
                "#7",
            ),
            (
                "Kumora (2010)/Season 01/[Tin][Kumora no Umi][02][1080p].mkv",
                "#2",
                "#2",
            ),
            ("Kumora (2010)/Season 01/Kumora.E09.1080p.mkv", "1x9", "1x9"),
            (
                "Kumora (2010)/Season 02/Kumora 2nd Season - 03.mkv",
                "2x3",
                "2x3",
            ),
            // Both 41 of season 2 and 41 of the series. With a letter the
            // season of the folder counts until somebody knows better.
            (
                "Kumora (2010)/Season 02/Kumora - Episode 41 - Tide.mkv",
                "2x41?",
                "2x41?",
            ),
            ("Kumora (2010)/Season 02/[Tin] Kumora - 04.mkv", "2x4?", ""),
            (
                "Kumora (2010)/Season 02/[Tin] Kumora no Umi (Season 2) - 29 (WEB 1080p).mkv",
                "2x29?",
                "",
            ),
            // No regular episodes, or no number at all.
            ("Kumora (2010)/Season 01/[Tin] Kumora OVA - 03.mkv", "", ""),
            ("Kumora (2010)/Season 01/[Tin] Umi 10 [1080p].mkv", "", ""),
            ("Kumora (2010)/Season 01/[Tin] Kumora [1080p].mkv", "", ""),
        ],
    );
}

#[test]
fn a_film_with_lines_for_spaces() {
    for file in [
        "Night_Ferry_2021_1080p_WEB-TIN.mkv",
        "Night_Ferry_(2021).mkv",
    ] {
        let path = format!("Night Ferry (2021)/{file}");
        let (entry, issue) = identify(Kind::Movies, &path, &Sidecars::new(), None, None);
        let entry = entry.expect(file);
        assert_eq!(
            (entry.title.as_str(), entry.year, issue),
            ("Night Ferry", Some(2021), None)
        );
    }
}

/// Title, year, season and episodes of a file in a TV library.
fn whole(path: &str) -> String {
    let (entry, issue) = identify(Kind::Tv, path, &Sidecars::new(), None, None);
    let Some(entry) = entry else {
        return issue.unwrap_or_default().to_owned();
    };
    let year = entry
        .year
        .map_or(String::new(), |year| format!(" ({year})"));
    format!("{}{year} {}", entry.title, said(&entry))
}

#[test]
fn a_file_can_be_only_its_number_in_a_season_folder() {
    for (path, is) in [
        // The year of the series, with brackets and without.
        ("Quay Calendar 1995/S01/E06.mkv", "Quay Calendar (1995) 1x6"),
        ("Quay Ø 2003/S01/E14.mp4", "Quay Ø (2003) 1x14"),
        ("Quay (2003)/S1/E6.mkv", "Quay (2003) 1x6"),
        ("Shows/Quay/S02/Ep 06.mkv", "Quay 2x6"),
        ("Quay/Season 2/Episode 6.mkv", "Quay 2x6"),
        ("Quay/Season 2/Episode.6.1080p.WEB.mkv", "Quay 2x6"),
        ("Quay/S02/06.mkv", "Quay 2x6"),
        ("Quay/S02/06 - Low Water.mkv", "Quay 2x6"),
        ("Quay/S02/E06 - Low Water.mkv", "Quay 2x6"),
        ("Quay/S02/E06 Low Water.mkv", "Quay 2x6"),
        ("Quay/S02/E06.Low.Water.mkv", "Quay 2x6"),
        ("Quay/S02/E06 - 10 Boats.mkv", "Quay 2x6"),
        ("Quay/S02/E06-E07.mkv", "Quay 2x6,7"),
        ("Quay/S02/E06E07.mkv", "Quay 2x6,7"),
        ("Quay/S02/E06-07.mkv", "Quay 2x6,7"),
        ("Quay/Specials/E02.mkv", "Quay 0x2"),
        ("Quay/S02/E00.mkv", "Quay 2x0"),
        ("Quay/S2012/E06.mkv", "Quay 2012x6"),
        ("Quay/S00/E02.mkv", "Quay 0x2"),
        // The same in other languages.
        ("Quay/Sæson 1/Afsnit 6.mkv", "Quay 1x6"),
        ("Quay/Säsong 1/Avsnitt 6.mkv", "Quay 1x6"),
        ("Quay/Sa\u{308}song 1/Avsnitt 6.mkv", "Quay 1x6"),
        ("Quay/2. Staffel/Folge 06.mkv", "Quay 2x6"),
        ("Quay/Saison 2/Épisode 6.mkv", "Quay 2x6"),
        ("Quay/2ª Temporada/Capítulo 06.mkv", "Quay 2x6"),
        ("Quay/Сезон 2/Серия 6.mkv", "Quay 2x6"),
        ("Quay/第2季/第06集.mkv", "Quay 2x6"),
        // A number that is no year belongs to the title.
        ("Quay 10/S01/E06.mkv", "Quay 10 1x6"),
        // A title that is only a number.
        ("1923/S01/E01.mkv", "1923 1x1"),
        ("42/S01/07.mkv", "42 1x7"),
        ("42 (2001)/S01/E07.mkv", "42 (2001) 1x7"),
        // A year between the series and its season is no title.
        ("Quay/2019/S01/E07.mkv", "Quay 1x7"),
        // Something else than an episode, or no number.
        ("Quay/S02/E06 - Trailer.mkv", "unrecognized_name"),
        ("Quay/S02/Low Water.mkv", "unrecognized_name"),
        ("Quay/S02/00.mkv", "unrecognized_name"),
        // No season, and nothing that is a series.
        ("Quay/E06.mkv", "unrecognized_name"),
        ("Quay/S4C/E06.mkv", "unrecognized_name"),
        ("S01/E06.mkv", "unrecognized_name"),
    ] {
        assert_eq!(whole(path), is, "{path}");
    }
}

#[test]
fn a_folder_that_holds_one_season() {
    for (folder, is) in [
        ("S01", Some(1)),
        ("s1", Some(1)),
        ("Season 01", Some(1)),
        ("Season 1 (2010)", Some(1)),
        ("Series 1", Some(1)),
        ("2nd Season", Some(2)),
        ("Sesong 3", Some(3)),
        ("Stagione 3", Some(3)),
        ("Seizoen 3", Some(3)),
        ("Sezon 3", Some(3)),
        ("シーズン3", Some(3)),
        ("S00", Some(0)),
        ("S2012", Some(2012)),
        ("S1080", None),
        ("Specials", Some(0)),
        // Series of their own.
        ("S4C", None),
        ("Season of Tides", None),
        ("Seasons", None),
        ("Series 7 The Quay", None),
        ("The 3rd Season of Tides", None),
        ("Quay S01", None),
        ("24", None),
        ("S", None),
    ] {
        assert_eq!(super::season(folder), is, "{folder}");
    }
}
