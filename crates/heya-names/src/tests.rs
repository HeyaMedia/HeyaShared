//! All names are invented. They have the shapes that releases have.
use super::*;

fn film(name: &str) -> Release {
    read(name, Kind::Film)
}

#[test]
fn the_year_ends_the_title() {
    let r = film("The.Quiet.Harbour.2021.PROPER.1080p.WEB-DL.DDP5.1.H.264-QUAY");
    assert_eq!(
        (r.title.as_str(), r.year),
        ("The Quiet Harbour", Some(2021))
    );
    assert_eq!((r.source, r.resolution), (Some(Source::Web), Some(1080)));
    assert_eq!(
        (r.group.as_deref(), r.version, r.repack),
        (Some("QUAY"), 2, false)
    );
    // A year can also be a title, and a title can hold one.
    assert_eq!(film("1931.2019.1080p.BluRay.x264-QUAY").title, "1931");
    let r = film("Tide.of.2068.2017.2160p.UHD.BluRay.REMUX.DV.HDR.HEVC-QUAY");
    assert_eq!((r.title.as_str(), r.year), ("Tide of 2068", Some(2017)));
    assert!(r.remux && r.hdr && r.dolby_vision);
}

#[test]
fn words_of_a_title_are_no_marks() {
    let r = film("Proper.French.Cam.2020.720p.HDTV.x264-QUAY");
    assert_eq!((r.title.as_str(), r.version), ("Proper French Cam", 1));
    assert!(r.languages.is_empty() && r.source == Some(Source::Tv));
}

#[test]
fn what_others_added_is_left_out() {
    for name in [
        "Night.Ferry.2021.1080p.WEB-DL.H.264-QUAY-xpost",
        "Night.Ferry.2021.1080p.WEB-DL.H.264-QUAY.mkv-xpost",
        "[03/40] \"Night.Ferry.2021.1080p.WEB-DL.H.264-QUAY.mkv\" yEnc",
        "abcdefghijklmnop/Night.Ferry.2021.1080p.WEB-DL.H.264-QUAY",
        "Night Ferry (2021) (1080p WEB-DL H264 AAC 2.0 English - QUAY)",
        "Night.Ferry.[2021].[1080p.WEB-DL.x264.QUAY]",
    ] {
        let r = film(name);
        assert_eq!(
            (r.title.as_str(), r.year),
            ("Night Ferry", Some(2021)),
            "{name}"
        );
        assert_eq!(r.group.as_deref(), Some("QUAY"), "{name}");
    }
    assert_eq!(
        film("Night.Ferry.2021.1080p.UHD.BluRay.DDP7.1.x265.Q-UAY")
            .group
            .as_deref(),
        Some("Q-UAY")
    );
}

#[test]
fn languages_are_spoken_and_not_written() {
    let r = film("Night.Ferry.2021.German.DL.1080p.BluRay.x264-QUAY");
    assert_eq!(r.languages, [Language::German]);
    assert!(r.several_languages);
    assert!(
        film("Night.Ferry.2021.Danish.Subs.1080p.BluRay.x264-QUAY")
            .languages
            .is_empty()
    );
}

#[test]
fn a_disc_is_not_an_encoding() {
    assert!(film("Night.Ferry.2021.1080p.Blu-ray.AVC.DTS-HD.MA.5.1-QUAY").whole_disc);
    let r = film("Night.Ferry.2021.1080p.BluRay.DTS-HD.MA.5.1.x264-QUAY");
    assert!(!r.whole_disc && !r.remux);
}

#[test]
fn episodes_in_each_way_to_write_them() {
    let series = |name: &str| {
        let r = read(name, Kind::Series);
        assert_eq!(r.title, "Harbour Tales", "{name}");
        (r.seasons, r.episodes)
    };
    assert_eq!(
        series("Harbour.Tales.S02E05.1080p.WEB.H264-QUAY"),
        (vec![2], vec![5])
    );
    assert_eq!(
        series("Harbour.Tales.S02E05E06.1080p.WEB.H264-QUAY"),
        (vec![2], vec![5, 6])
    );
    assert_eq!(
        series("Harbour.Tales.S02E05-E08.1080p.WEB.H264-QUAY"),
        (vec![2], vec![5, 6, 7, 8])
    );
    assert_eq!(
        series("Harbour Tales - 2x05 - Low Tide [1080p]"),
        (vec![2], vec![5])
    );
    assert_eq!(
        series("Harbour.Tales.S02.1080p.WEB.H264-QUAY"),
        (vec![2], vec![])
    );
    assert_eq!(
        series("Harbour.Tales.S01-S03.1080p.WEB.H264-QUAY"),
        (vec![1, 2, 3], vec![])
    );
    let r = read(
        "Harbour.Tales.2019.S01E01.720p.HDTV.x264-QUAY",
        Kind::Series,
    );
    assert_eq!((r.title.as_str(), r.year), ("Harbour Tales", Some(2019)));
    let r = read("Harbour.News.2026.03.05.1080p.WEB.H264-QUAY", Kind::Series);
    let day = Date {
        year: 2026,
        month: 3,
        day: 5,
    };
    assert_eq!((r.title.as_str(), r.aired), ("Harbour News", Some(day)));
}

#[test]
fn odd_packs_and_pieces() {
    let series = |name: &str| read(name, Kind::Series);
    assert_eq!(
        series("Harbour.Tales.S01E05a.720p.WEB.H264-QUAY").piece,
        Some(Piece::HalfEpisode)
    );
    assert_eq!(
        series("Harbour.Tales.S05.EXTRAS.720p.BluRay.x264-QUAY").piece,
        Some(Piece::Extras)
    );
    let part = series("Harbour.Tales.S02.Part.1.1080p.WEB.H264-QUAY");
    assert_eq!(
        (part.seasons, part.piece),
        (vec![2], Some(Piece::PartOfSeason))
    );
    assert_eq!(
        series("Harbour Tales Season 1 to 5 1080p").seasons,
        [1, 2, 3, 4, 5]
    );
    assert_eq!(
        series("Harbour.Tales.S01.S02.S04.1080p.WEB.H264-QUAY").seasons,
        [1, 2, 4]
    );
    // A range that runs backwards is not guessed at.
    assert!(
        series("Harbour.Tales.S01E09-E02.1080p.WEB.H264-QUAY")
            .episodes
            .is_empty()
    );
    assert_eq!(
        series("Harbour.Tales.S03E01.S03E02.1080p.WEB.H264-QUAY").episodes,
        [1, 2]
    );
    assert_eq!(
        series("Harbour.Tales.2x04.2x05.720p.HDTV.x264-QUAY").episodes,
        [4, 5]
    );
    let day = series("Harbour.News.2026.25.03.1080p.WEB.H264-QUAY").aired;
    assert_eq!(
        day,
        Some(Date {
            year: 2026,
            month: 3,
            day: 25
        })
    );
    let r = series("9-1-1.S03E02.1080p.WEB.H264-QUAY");
    assert_eq!((r.title.as_str(), r.episodes), ("9-1-1", vec![2]));
    let r = series("1931.S01E02.1080p.WEB.H264-QUAY");
    assert_eq!((r.title.as_str(), r.year), ("1931", None));
}

#[test]
fn a_posting_that_was_cut_off_is_read_from_its_front() {
    let name = "[Quay] Umi no Tegami S01E03 1080p WEB-DL H.264 (Multi-Subs) [1/9] - \"Umi.no.Teg";
    let r = read(name, Kind::Series);
    assert_eq!((r.title.as_str(), r.episodes), ("Umi no Tegami", vec![3]));
    assert_eq!(r.group.as_deref(), Some("Quay"));
    let name = "[Quay] Umi no Tegami - 10 [1080p] [2/8] - \"Some Other File.rar\"";
    assert_eq!(read(name, Kind::Anime).absolute, [10]);
}

#[test]
fn a_word_of_the_episode_is_no_source() {
    let r = read(
        "Harbour.Tales.S05E09.Mended.Cam.1080p.WEB-DL.H.264-QUAY",
        Kind::Series,
    );
    assert_eq!(r.source, Some(Source::Web));
}

#[test]
fn anime_counts_from_the_start() {
    let r = read(
        "[Quay] Umi no Tegami - 27v2 (1080p) [0A1B2C3D].mkv",
        Kind::Anime,
    );
    assert_eq!(
        (r.title.as_str(), r.absolute.as_slice()),
        ("Umi no Tegami", &[27][..])
    );
    assert_eq!((r.group.as_deref(), r.version), (Some("Quay"), 2));
    let r = read("[Quay] Umi no Tegami S2 - 05 [1080p][HEVC]", Kind::Anime);
    assert_eq!((r.seasons, r.episodes), (vec![2], vec![5]));
}

#[test]
fn titles_are_compared_without_their_dress() {
    assert_eq!(fold("Amélie & Søn: Part 2"), fold("Amelie and søn part 2"));
    assert_eq!(loose("The Cat & the Dog"), loose("Cat Dog"));
}

#[test]
fn any_text_is_read_without_a_fall() {
    for name in [
        "",
        "-",
        "[",
        "½",
        "S01E",
        "2021",
        "((((",
        "é.S01E01-é",
        "1080p",
        "[a] ",
    ] {
        for kind in [Kind::Film, Kind::Series, Kind::Anime] {
            read(name, kind);
        }
    }
}

#[test]
fn an_album_is_found_in_any_order() {
    let wanted = |name: &str| album(name, &["The Tin Lanterns"], &["Salt & Rope"]);
    for name in [
        "Tin_Lanterns-Salt_and_Rope-WEB-2019-QUAY",
        "The Tin Lanterns - Salt & Rope (2019) [FLAC]",
        "2019 - Salt And Rope - The.Tin.Lanterns-CD-FLAC-2019-QUAY",
    ] {
        let a = wanted(name);
        assert!(a.artist && a.title, "{name}");
        assert_eq!(
            (a.year, a.rest.len()),
            (Some(2019), 0),
            "{name}: {:?}",
            a.rest
        );
    }
    let a = wanted("The_Tin_Lanterns-Salt_And_Rope-(DELUXE)-2CD-FLAC-2019-QUAY");
    assert_eq!(
        (a.lossless, a.discs, a.medium),
        (Some(true), Some(2), Some(Medium::Cd))
    );
    assert_eq!(
        (a.group.as_deref(), a.notes),
        (Some("QUAY"), vec!["deluxe".to_owned()])
    );
    let a = wanted("Tin Lanterns - Salt and Rope [24bit-96kHz WEB FLAC]");
    assert_eq!(
        (a.bits, a.kilohertz, a.medium),
        (Some(24), Some(96), Some(Medium::Web))
    );
    let a = wanted("Tin Lanterns - Salt and Rope MP3 V0");
    assert_eq!((a.lossless, a.rate), (Some(false), Some(245)));
    assert_eq!(
        wanted("Tin Lanterns - Salt and Rope (320 kbps)").rate,
        Some(320)
    );
}

#[test]
fn another_album_leaves_words_over() {
    let a = album(
        "Tin Lanterns - Beyond Salt and Rope - 2021",
        &["Tin Lanterns"],
        &["Salt and Rope"],
    );
    assert_eq!(a.rest, ["beyond"]);
    let a = album(
        "Tin Lanterns - Discography 1999-2019 FLAC",
        &["Tin Lanterns"],
        &["Salt"],
    );
    assert!(a.many && !a.title);
}

#[test]
fn hard_titles_of_albums() {
    // Called as the artist, once and twice.
    assert!(
        album(
            "Tin_Lanterns-Tin_Lanterns-WEB-2019-QUAY",
            &["Tin Lanterns"],
            &["Tin Lanterns"]
        )
        .title
    );
    assert!(album("Tin Lanterns (2019)", &["Tin Lanterns"], &["Tin Lanterns"]).title);
    let a = album("Tin Lanterns - 1931 (2019)", &["Tin Lanterns"], &["1931"]);
    assert_eq!((a.title, a.year), (true, Some(2019)));
    assert!(album("T.I.N - ...So Far-WEB-2019-QUAY", &["TIN"], &["...So Far"]).title);
    assert!(
        !album(
            "Tin Lanterns - Harbour (2019)",
            &["Tin Lanterns"],
            &["Salt"]
        )
        .title
    );
    for name in ["", "-", "é-", "&", "’’", "日本-語", "1999-2000"] {
        album(name, &["", "é"], &["日本", ""]);
    }
}

#[test]
fn a_special_is_never_a_whole_season() {
    let special = |name: &str| read(name, Kind::Series).piece == Some(Piece::Special);
    assert!(special(
        "Harbour.Tales.S05.The.Long.Way.Special.720p.HDTV.x264-QUAY"
    ));
    assert!(special(
        "Harbour.Tales.S12.Special.Low.Tide.1080p.WEB-DL.H.264-QUAY"
    ));
    assert!(special(
        "Harbour.Tales.S05E00.A.Look.Back.1080p.WEB.H264-QUAY"
    ));
    assert!(!special(
        "Harbour.Tales.S05E01.A.Special.Day.1080p.WEB.H264-QUAY"
    ));
}

#[test]
fn anime_in_odd_dress() {
    let anime = |name: &str| read(name, Kind::Anime);
    let r = anime("[Quay][OtherSubs] Umi no Tegami - 06 (BDRip 1920x1080 x264 FLAC)");
    assert_eq!((r.title.as_str(), r.absolute), ("Umi no Tegami", vec![6]));
    let r = anime(
        "[QY] Umi no Tegami [BDRip] [1080p] [1+8] - [QY] Umi no Tegami - 13 [0A1B2C3D].mkv yEnc",
    );
    assert_eq!((r.absolute, r.resolution), (vec![13], Some(1080)));
    let r = anime("[Quay]Umi.no.Tegami.-.09.(Dual Audio.10bit.BD1080p.x265)");
    assert_eq!((r.source, r.resolution), (Some(Source::Bluray), Some(1080)));
    let r = anime("Umi.no.Tegami.E04.1080p.BluRay.x264-QUAY");
    assert_eq!((r.title.as_str(), r.absolute), ("Umi no Tegami", vec![4]));
    let r = anime("Umi.no.Tegami.S01E031080p.BluRay.FLAC.5.1.H264-QUAY");
    assert_eq!(
        (r.seasons, r.episodes, r.resolution),
        (vec![1], vec![3], Some(1080))
    );
}

#[test]
fn a_source_is_not_two_languages() {
    let several = |name: &str| read(name, Kind::Series).several_languages;
    assert!(!several(
        "Harbor.Lanterns.S01E01.DANiSH.1080p.WEB-DL.H.264-QUAY"
    ));
    assert!(!several("Harbor Lanterns S01E01 1080p WEB DL H 264-QUAY"));
    assert!(several(
        "Harbor.Lanterns.S01E01.GERMAN.DL.1080p.WEB-DL.H264-QUAY"
    ));
    assert!(several(
        "Harbor.Lanterns.S01E01.MULTi.1080p.WEB-DL.H264-QUAY"
    ));
}

#[test]
fn the_title_of_an_episode_is_no_language() {
    let beside = |name: &str| languages_beside(name, Kind::Series, "Captain Danish");
    let name = "Harbor.Lanterns.S01E01.Captain.Danish.1080p.WEB-DL.H.264-QUAY";
    assert_eq!(read(name, Kind::Series).languages, [Language::Danish]);
    assert!(beside(name).is_empty());
    let dubbed = "Harbor.Lanterns.S01E01.Captain.Danish.GERMAN.1080p.WEB-DL-QUAY";
    assert_eq!(beside(dubbed), [Language::German]);
    let danish = "Harbor.Lanterns.S01E01.Captain.Danish.DANiSH.1080p.WEB-DL-QUAY";
    assert_eq!(beside(danish), [Language::Danish]);
}

#[test]
fn words_that_are_no_languages() {
    let r = film("Night Ferry 2021 AMZN ViE WEB-DL 2160p DDP 5.1 HEVC-QUAY");
    assert!(r.languages.is_empty(), "{:?}", r.languages);
    let r = read(
        "Harbour.Tales.S03E14.Ben.Quay.1080p.BluRay.x264-QUAY",
        Kind::Series,
    );
    assert!(r.languages.is_empty(), "{:?}", r.languages);
    let r = film("Night.Ferry.2021.Vietnamese.1080p.WEB-DL.H.264-QUAY");
    assert_eq!(r.languages, [Language::Vietnamese]);
}

#[test]
fn pictures_of_other_sizes() {
    let lines = |name: &str| read(name, Kind::Series).resolution;
    assert_eq!(
        lines("Harbour.Tales.S01E01.960p.WEB-DL.H.264-QUAY"),
        Some(720)
    );
    assert_eq!(
        lines("Harbour.Tales.S01E01.1440p.WEB-DL.H.264-QUAY"),
        Some(1080)
    );
}

#[test]
fn several_episodes_can_also_count_from_the_start() {
    let r = read(
        "Harbour Tales (2012) - S02E19-E21 - 045-047 [1080p]",
        Kind::Anime,
    );
    assert_eq!((r.seasons, r.episodes), (vec![2], vec![19, 20, 21]));
    let r = read("Harbour Tales - S02E19 - 045 [1080p]", Kind::Anime);
    assert_eq!((r.seasons, r.episodes), (vec![2], vec![19]));
    assert_eq!(fold("Harbour D×D"), fold("Harbour DxD"));
}

/// Every usual way to write that one file holds several episodes.
#[test]
fn a_file_with_several_episodes_names_them_all() {
    let read = |name: &str| {
        let r = crate::read(name, crate::Kind::Series);
        (r.seasons, r.episodes)
    };
    for (name, last) in [
        ("Tide S01E01E02E03 1080p WEB-DL", 3),
        ("Tide.S01E01E02E03.1080p.WEB-DL.x264-QUAY", 3),
        ("Tide - S01E01-E03 [WEBDL-1080p]", 3),
        ("Tide - S01E01-03 [WEBDL-1080p]", 3),
        ("Tide - S01E01-E02-E03 - Fog", 3),
        ("Tide - S01E01-02-03 - Fog", 3),
        ("Tide - S01E01.S01E02.S01E03 - Fog", 3),
        ("Tide - S01E01-S01E03 - Fog", 3),
        ("Tide S01E01 E02 E03", 3),
        ("Tide S01E01+E02+E03", 3),
        ("Tide S01E01&E02", 2),
        ("Tide S01E01 & E02", 2),
        ("Tide 1x01-02", 2),
        ("Tide 1x01-1x03", 3),
        ("Tide 1x01x02x03", 3),
        ("Tide 1x01-x02", 2),
        ("Tide s01e01-e02", 2),
        ("Tide S01E01_E02", 2),
        ("Tide S01 E01-E03", 3),
        ("Tide S01.E01.E02", 2),
        ("Tide Season 1 Episode 1-3", 3),
    ] {
        let all: Vec<u16> = (1..=last).collect();
        assert_eq!(read(name), (vec![1], all), "{name}");
    }
    // One episode, with a number behind it that is none.
    for name in [
        "Tide S01E01 - 24 Hours",
        "Tide S01E01 - 100 Days",
        "Tide - S01E01 - 2 Broke Men",
        "Tide.S01E01.1080p.WEB-DL.DD5.1-02",
        "Tide S01E01-720p",
    ] {
        assert_eq!(read(name), (vec![1], vec![1]), "{name}");
    }
}
