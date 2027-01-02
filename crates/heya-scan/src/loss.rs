//! When files that are gone need the answer of a person.

/// More titles than this never vanish without a question, nor more than a
/// twentieth of a library that is not small, nor most of a small one.
const MOST: u64 = 500;
const SHARE: u64 = 20;
const FEW: u64 = 50;
const SMALL: u64 = 10;

/// Whether `lost` of `all` titles are so many that a disk may be away. Count
/// what one file plays: films, episodes, songs and books.
pub fn too_many(lost: u64, all: u64) -> bool {
    lost > MOST.min((all / SHARE).max(FEW)) || lost > SMALL && lost > all / 2
}

/// The same for a folder that is still there and has nothing in it any more. An
/// empty mount point looks like this.
pub fn emptied(lost: u64) -> bool {
    lost >= SMALL
}

#[test]
fn a_question_is_asked_when_much_is_gone_at_once() {
    // Most of a small library, but not a few of it.
    assert!(!too_many(0, 0) && !too_many(4, 5) && !too_many(10, 12));
    assert!(too_many(11, 20) && too_many(11, 21));
    assert!(!too_many(11, 22) && !too_many(11, 40));
    // A twentieth of a larger one, and never more than 500.
    assert!(!too_many(50, 400) && too_many(51, 400));
    assert!(!too_many(100, 2_000) && too_many(101, 2_000));
    assert!(!too_many(500, 300_000) && too_many(501, 300_000));
    assert!(emptied(10) && !emptied(9));
}
