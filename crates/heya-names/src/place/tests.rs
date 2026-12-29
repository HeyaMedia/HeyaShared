use super::*;
use crate::{Kind, read};

/// Two seasons with three episodes each, and one special.
fn lanterns() -> Vec<Episode> {
    let titles = [
        ("The Quay", 1, 1),
        ("Low Water", 1, 2),
        ("A Lamp Goes Out", 1, 3),
        ("New Harbor", 2, 1),
        ("The Long Pier", 2, 2),
        ("Storm Bell", 2, 3),
        ("The Summer Feast", 0, 1),
    ];
    let one = |(at, (title, season, number)): (usize, (&str, u16, u16))| Episode {
        title: title.into(),
        aired: Some(Date {
            year: 2020,
            month: 1,
            day: 1 + at as u8,
        }),
        places: vec![
            Place {
                order: Order::Own,
                season,
                number,
                absolute: None,
            },
            Place {
                order: Order::Tvdb,
                season,
                number,
                absolute: (season > 0).then_some(at as u16 + 1),
            },
        ],
    };
    titles.into_iter().enumerate().map(one).collect()
}

fn names() -> Names {
    let season = |number, name: &str| (number, vec![name.to_owned()]);
    Names {
        titles: vec!["Harbor Lanterns!".into(), "Minato no Akari".into()],
        aliases: vec!["Harbour Lanterns".into()],
        seasons: vec![
            season(1, "Harbor Lanterns!"),
            season(2, "Harbor Lanterns!!"),
            season(3, "Winter Tide"),
        ],
    }
}

fn at(name: &str) -> (Vec<usize>, Option<Doubt>) {
    let release = read(name, Kind::Anime);
    let placed = place(&release, &lanterns(), means(&release, &names()));
    placed.map_or((Vec::new(), None), |p| (p.episodes, p.doubt))
}

#[test]
fn a_title_means_a_season() {
    let meant = |name: &str| means(&read(name, Kind::Anime), &names());
    assert_eq!(meant("[Quay] Harbor Lanterns! - 01"), Means::Series);
    assert_eq!(meant("[Quay] Harbor Lanterns!! - 01"), Means::Season(2));
    assert_eq!(meant("[Quay] Harbour Lanterns 2 - 01"), Means::Season(2));
    assert_eq!(
        meant("[Quay] Minato no Akari Winter Tide - 01"),
        Means::Season(3)
    );
    assert_eq!(meant("[Quay] Harbour Lanterns - 01"), Means::Series);
    assert_eq!(meant("[Quay] Harbor Lanterns Zero - 01"), Means::Unclear);
    // There is no ninth season.
    assert_eq!(meant("[Quay] Harbor Lanterns 9 - 01"), Means::Unclear);
}

#[test]
fn numbers_lead_to_episodes() {
    assert_eq!(
        at("Harbor.Lanterns.S02E02.1080p.WEB-DL-QUAY"),
        (vec![4], None)
    );
    assert_eq!(
        at("Harbor.Lanterns.S02.1080p.WEB-DL-QUAY"),
        (vec![3, 4, 5], None)
    );
    assert_eq!(at("[Quay] Harbor Lanterns! - 05 [1080p]"), (vec![4], None));
    assert_eq!(at("[Quay] Harbor Lanterns!! - 01 [1080p]"), (vec![3], None));
    assert_eq!(at("[Quay] Harbor Lanterns!-05 [1080p]"), (vec![4], None));
    // Counted from the start, though a season stands there.
    assert_eq!(
        at("[Quay] Harbor Lanterns! Season 2 - 05 [1080p]"),
        (vec![4], None)
    );
    assert_eq!(
        at("Harbor Lanterns - S02E02 - 005 - 1080p"),
        (vec![4], None)
    );
    assert_eq!(
        at("Harbor.Lanterns.2020.01.03.1080p.WEB-DL-QUAY"),
        (vec![2], None)
    );
}

#[test]
fn what_is_not_clear_is_not_called_certain() {
    let doubt = |name: &str| at(name).1;
    assert_eq!(
        doubt("[Quay] Harbor Lanterns Zero - 02 [1080p]"),
        Some(Doubt::Title)
    );
    // The episode's own title settles it.
    assert_eq!(
        doubt("[Quay] Harbor Lanterns Zero - 02 - Low Water [1080p]"),
        None
    );
    let more = at("Harbor.Lanterns.S02E03E04.1080p.WEB-DL-QUAY");
    assert_eq!(more, (vec![5], Some(Doubt::Missing)));
    assert!(at("[Quay] Harbor Lanterns! - 02.5 [1080p]").0.is_empty());
    assert_eq!(
        at("Harbor.Lanterns.S01E00.The.Summer.Feast.1080p-QUAY").0,
        [6]
    );
}

#[test]
fn the_title_of_the_episode_chooses_the_order() {
    let mut episodes = lanterns();
    // The people who name releases show the first two the other way round.
    for (at, number) in [(0, 2), (1, 1)] {
        episodes[at].places.push(Place {
            order: Order::Scene,
            season: 1,
            number,
            absolute: None,
        });
    }
    let placed = |name: &str| {
        let release = read(name, Kind::Series);
        place(&release, &episodes, Means::Series).unwrap()
    };
    let bare = placed("Harbor.Lanterns.S01E01.1080p.WEB-DL-QUAY");
    assert_eq!((bare.episodes, bare.doubt), (vec![1], Some(Doubt::Orders)));
    let named = placed("Harbor.Lanterns.S01E01.The.Quay.1080p.WEB-DL-QUAY");
    assert_eq!((named.episodes, named.doubt), (vec![0], None));
}
