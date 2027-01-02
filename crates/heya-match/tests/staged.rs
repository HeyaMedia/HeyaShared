//! Exercise decisions that a caller can make as catalog records arrive.
use heya_match::{
    Track,
    rules::{Compare, Coverage, Proof, listed::Advisory},
};
fn song(title: &str) -> Track {
    Track {
        title: title.into(),
        duration_ms: Some(120_000),
        ..Default::default()
    }
}

#[test]
fn the_union_of_editions_can_prove_a_title_but_cannot_win_a_single_edition_vote() {
    let files = [
        ("Amber Wheel".into(), Some(120_000)),
        ("Tide Mill".into(), Some(120_000)),
    ];
    let mut proof = Coverage::new(&files, Compare::Exact);
    proof.add(&[&song("Amber Wheel")]);
    proof.add(&[&song("Tide Mill")]);
    assert!(!proof.complete());
    let held = proof.finish(false);
    assert_eq!(held.in_one, 1);
    assert_eq!(Proof::All.accepts(files.len(), &held), Some(true));
}

#[test]
fn the_last_missing_list_can_change_a_refusal() {
    let files = [("Amber Wheel".into(), Some(120_000))];
    for (waiting, half, all) in [(true, None, None), (false, Some(true), Some(false))] {
        let held = Coverage::new(&files, Compare::Names).finish(waiting);
        assert_eq!(Proof::Half.accepts(files.len(), &held), half);
        assert_eq!(Proof::All.accepts(files.len(), &held), all);
    }
}

#[test]
fn one_list_entry_cannot_count_twice() {
    let files = [("Tide Mill".into(), None), ("Tide Mill".into(), None)];
    let mut lists = Coverage::new(&files, Compare::Names);
    lists.add(&[&song("Tide Mill")]);
    let held = lists.finish(false);
    assert_eq!(held.in_one, 1);
    assert_eq!(Proof::All.accepts(files.len(), &held), Some(false));
    assert_eq!(Proof::Half.accepts(files.len(), &held), Some(true));
}

#[test]
fn contradictory_advisories_leave_the_choice_open() {
    for (title, value, itunes, expected) in [
        ("Ink Roof", "4", true, Some(true)),
        ("Ink Roof", "2", true, Some(false)),
        ("Ink Roof", "4", false, None),
        ("Ink Roof [Explicit]", "2", true, None),
        ("Ink Roof (Clean)", "explicit", false, None),
        ("Clean Ink", "", false, None),
    ] {
        let mut advice = Advisory::default();
        advice.title(title);
        advice.tag(value, itunes);
        assert_eq!(advice.result(), expected);
    }
}
